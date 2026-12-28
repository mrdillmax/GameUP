//! Target-keyed history storage, atomic temp writes, and capture installation.

use super::*;

pub(super) fn normalized_target(target: &Path) -> io::Result<PathBuf> {
    match fs::symlink_metadata(target) {
        Ok(meta) if meta.is_dir() && !meta.file_type().is_symlink() => target.canonicalize(),
        Ok(_) => std::path::absolute(target),
        Err(err) if err.kind() == ErrorKind::NotFound => std::path::absolute(target),
        Err(err) => Err(err),
    }
}

fn target_key(target: &Path) -> Result<(PathBuf, String), HistoryError> {
    let normalized = normalized_target(target)?;
    let text = normalized.to_string_lossy();
    let key = crate::lt::sha1_hex(text.as_bytes())
        .map_err(|err| HistoryError::InvalidState(format!("cannot key history target: {err}")))?;
    Ok((normalized, key))
}

/// Directory holding the history entry for `target`.
pub fn entry_dir(root: &Path, target: &Path) -> Result<PathBuf, HistoryError> {
    let (_, key) = target_key(target)?;
    Ok(root.join(key))
}

fn state_path(entry: &Path) -> PathBuf {
    entry.join("state.json")
}

pub(super) fn backup_path(entry: &Path, rel: &Path) -> PathBuf {
    entry.join("files").join(rel)
}

pub(super) fn validate_rel(rel: &Path) -> Result<(), HistoryError> {
    if diff::is_safe_relative_path(rel) {
        Ok(())
    } else {
        Err(HistoryError::UnsafePath(rel.to_path_buf()))
    }
}

pub(super) fn validate_state(state: &HistoryState) -> Result<(), HistoryError> {
    if state.version != HISTORY_VERSION {
        return Err(HistoryError::InvalidState(format!(
            "unsupported version {}",
            state.version
        )));
    }
    if !state.target.is_absolute() {
        return Err(HistoryError::UnsafePath(state.target.clone()));
    }
    for rel in state
        .files
        .iter()
        .chain(state.added.iter())
        .chain(state.dirs.iter())
    {
        validate_rel(rel)?;
    }
    Ok(())
}

pub(super) fn read_state(entry: &Path) -> Result<Option<HistoryState>, HistoryError> {
    let path = state_path(entry);
    let data = match fs::read(&path) {
        Ok(data) => data,
        Err(err) if err.kind() == ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(HistoryError::Io(err)),
    };
    let state: HistoryState = serde_json::from_slice(&data)?;
    validate_state(&state)?;
    Ok(Some(state))
}

fn unique_temp_path(parent: &Path, tag: &str) -> PathBuf {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let id = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    parent.join(format!(
        ".{tag}.gameup-history.{}-{id}.tmp",
        std::process::id()
    ))
}

fn create_temp_file(parent: &Path, tag: &str) -> io::Result<(PathBuf, File)> {
    for _ in 0..16 {
        let path = unique_temp_path(parent, tag);
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
        {
            Ok(file) => return Ok((path, file)),
            Err(err) if err.kind() == ErrorKind::AlreadyExists => continue,
            Err(err) => return Err(err),
        }
    }
    Err(io::Error::new(
        ErrorKind::AlreadyExists,
        "could not create a unique history temporary file",
    ))
}

fn write_temp_then_rename(
    dst: &Path,
    tag: &str,
    write_fn: impl FnOnce(&mut File) -> io::Result<()>,
) -> io::Result<()> {
    let parent = dst.parent().unwrap_or_else(|| Path::new("."));
    let (tmp, mut file) = create_temp_file(parent, tag)?;
    let result = (|| -> io::Result<()> {
        write_fn(&mut file)?;
        file.flush()?;
        file.sync_all()?;
        drop(file);
        fs::rename(&tmp, dst)?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}

fn write_json_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    write_temp_then_rename(path, "state", |file| file.write_all(bytes))
}

pub(super) fn copy_file_atomic(src: &Path, dst: &Path) -> io::Result<()> {
    let permissions = fs::metadata(src)?.permissions();
    write_temp_then_rename(dst, "restore", |output| {
        let mut input = File::open(src)?;
        io::copy(&mut input, output)?;
        output.set_permissions(permissions)?;
        Ok(())
    })
}

pub(super) fn unique_capture_dir(root: &Path, key: &str) -> PathBuf {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let id = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    root.join(format!(
        ".{key}.capture-{}-{id}",
        std::process::id()
    ))
}

struct CaptureGuard {
    path: PathBuf,
    active: bool,
}

impl Drop for CaptureGuard {
    fn drop(&mut self) {
        if self.active {
            let _ = fs::remove_dir_all(&self.path);
        }
    }
}

fn remove_existing_entry(entry: &Path) -> Result<(), HistoryError> {
    match fs::symlink_metadata(entry) {
        Ok(meta) if meta.is_dir() && !meta.file_type().is_symlink() => {
            fs::remove_dir_all(entry)?;
            Ok(())
        }
        Ok(_) => Err(HistoryError::UnsafePath(entry.to_path_buf())),
        Err(err) if err.kind() == ErrorKind::NotFound => Ok(()),
        Err(err) => Err(HistoryError::Io(err)),
    }
}

fn install_capture(root: &Path, key: &str, temp: &Path) -> Result<(), HistoryError> {
    let entry = root.join(key);
    let mut replaced: Option<PathBuf> = None;
    match fs::symlink_metadata(&entry) {
        Ok(meta) if meta.is_dir() && !meta.file_type().is_symlink() => {
            let old = unique_capture_dir(root, &format!("{key}.replaced"));
            fs::rename(&entry, &old)?;
            replaced = Some(old);
        }
        Ok(_) => return Err(HistoryError::UnsafePath(entry)),
        Err(err) if err.kind() == ErrorKind::NotFound => {}
        Err(err) => return Err(HistoryError::Io(err)),
    }
    if let Err(err) = fs::rename(temp, &entry) {
        if let Some(old) = &replaced {
            let _ = fs::rename(old, &entry);
        }
        return Err(HistoryError::Io(err));
    }
    if let Some(old) = replaced {
        let _ = fs::remove_dir_all(old);
    }
    Ok(())
}

pub(super) fn store_capture(
    root: &Path,
    target: &Path,
    mode: HistoryMode,
    preview: CapturePreview,
) -> Result<HistoryInfo, HistoryError> {
    let state = HistoryState {
        version: HISTORY_VERSION,
        target: target.to_path_buf(),
        mode,
        files: preview.files,
        added: preview.added,
        dirs: preview.dirs,
        target_existed: preview.target_existed,
        created_unix_secs: now_unix_secs(),
    };
    if mode == HistoryMode::Selective && state.files.is_empty() && state.added.is_empty() {
        // A no-op update supersedes any older snapshot for this target.
        let key = target_key(target)?.1;
        remove_existing_entry(&root.join(key))?;
        return Ok(HistoryInfo {
            state,
            stored_bytes: 0,
        });
    }
    fs::create_dir_all(root)?;
    let key = target_key(target)?.1;
    let temp = unique_capture_dir(root, &key);
    let mut guard = CaptureGuard {
        path: temp.clone(),
        active: true,
    };
    fs::create_dir_all(&temp)?;
    let mut stored_bytes = 0u64;
    for rel in &state.files {
        validate_rel(rel)?;
        let src = target.join(rel);
        let meta = fs::symlink_metadata(&src)?;
        if !meta.is_file() || meta.file_type().is_symlink() {
            continue;
        }
        let dst = backup_path(&temp, rel);
        if let Some(parent) = dst.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::copy(&src, &dst)?;
        stored_bytes = stored_bytes.saturating_add(meta.len());
    }
    let bytes = serde_json::to_vec_pretty(&state)?;
    write_json_atomic(&temp.join("state.json"), &bytes)?;
    install_capture(root, &key, &temp)?;
    guard.active = false;
    Ok(HistoryInfo { state, stored_bytes })
}

pub(super) fn now_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}
