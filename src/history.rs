//! Optional rollback history (SPEC C16).
//!
//! Off by default. When enabled for an update, GameUP saves the files that
//! will be replaced or deleted (or the whole previous target tree for a clean
//! reinstall) under `<cache>/gameup/history/<target-key>/`. A rollback restores
//! that previous version; history usage can be inspected and cleaned up.

use crate::diff;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::fs::{self, File, OpenOptions};
use std::io::{self, ErrorKind, Write};
use std::path::{Component, Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

pub const HISTORY_VERSION: u32 = 1;
const KEY_LEN: usize = 40;

#[derive(Debug, thiserror::Error)]
pub enum HistoryError {
    #[error("history I/O error: {0}")]
    Io(#[from] io::Error),
    #[error("history JSON error: {0}")]
    Json(#[from] serde_json::Error),
    #[error("invalid history state: {0}")]
    InvalidState(String),
    #[error("history contains an unsafe path: '{0}'")]
    UnsafePath(PathBuf),
    #[error("history entry belongs to target '{expected}', not '{actual}'")]
    TargetMismatch { expected: PathBuf, actual: PathBuf },
    #[error("no rollback history for target '{}'", .0.display())]
    Missing(PathBuf),
}

/// Which update pipeline created the history entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum HistoryMode {
    Selective,
    Reinstall,
}

impl HistoryMode {
    pub fn label(self) -> &'static str {
        match self {
            HistoryMode::Selective => "Selective",
            HistoryMode::Reinstall => "Reinstall",
        }
    }
}

/// Opt-in history controls carried by the update option structs.
#[derive(Debug, Clone, Default)]
pub struct HistoryOptions {
    pub enabled: bool,
    /// Override storage root (tests/tools); default is [`default_root`].
    pub root: Option<PathBuf>,
}

impl HistoryOptions {
    pub fn effective_root(&self) -> PathBuf {
        self.root.clone().unwrap_or_else(default_root)
    }
}

/// What enabling history would store for an update, computed before any
/// target file is modified so callers can show its disk cost.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CapturePreview {
    /// Existing regular files that will be backed up (relative paths).
    pub files: Vec<PathBuf>,
    /// Relative paths that do not exist yet and will be removed on rollback.
    pub added: Vec<PathBuf>,
    /// Relative directories present before a reinstall.
    pub dirs: Vec<PathBuf>,
    /// Total logical bytes of [`Self::files`].
    pub bytes: u64,
    /// Whether the target directory existed before a reinstall.
    pub target_existed: bool,
}

fn default_target_existed() -> bool {
    true
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HistoryState {
    pub version: u32,
    pub target: PathBuf,
    pub mode: HistoryMode,
    /// Relative paths whose previous bytes are stored in the entry.
    pub files: Vec<PathBuf>,
    /// Relative paths that did not exist before the update (removed on rollback).
    pub added: Vec<PathBuf>,
    /// Relative directories restored for a reinstall (files imply parents).
    #[serde(default)]
    pub dirs: Vec<PathBuf>,
    /// False when a reinstall started from a missing target.
    #[serde(default = "default_target_existed")]
    pub target_existed: bool,
    pub created_unix_secs: u64,
}

impl HistoryState {
    fn empty(target: PathBuf, mode: HistoryMode) -> Self {
        Self {
            version: HISTORY_VERSION,
            target,
            mode,
            files: Vec::new(),
            added: Vec::new(),
            dirs: Vec::new(),
            target_existed: true,
            created_unix_secs: now_unix_secs(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HistoryInfo {
    pub state: HistoryState,
    /// Logical bytes of the backed-up files.
    pub stored_bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RollbackReport {
    pub restored_files: usize,
    pub removed_added: usize,
    pub bytes_restored: u64,
    pub history_bytes_freed: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct HistoryCleanup {
    pub removed_entries: usize,
    pub bytes_freed: u64,
}

/// Default history storage root: `<cache>/gameup/history`.
pub fn default_root() -> PathBuf {
    crate::lifecycle::cache_dir().join("history")
}

fn normalized_target(target: &Path) -> io::Result<PathBuf> {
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

fn backup_path(entry: &Path, rel: &Path) -> PathBuf {
    entry.join("files").join(rel)
}

fn validate_rel(rel: &Path) -> Result<(), HistoryError> {
    if diff::is_safe_relative_path(rel) {
        Ok(())
    } else {
        Err(HistoryError::UnsafePath(rel.to_path_buf()))
    }
}

fn validate_state(state: &HistoryState) -> Result<(), HistoryError> {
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

fn read_state(entry: &Path) -> Result<Option<HistoryState>, HistoryError> {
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

fn copy_file_atomic(src: &Path, dst: &Path) -> io::Result<()> {
    let permissions = fs::metadata(src)?.permissions();
    write_temp_then_rename(dst, "restore", |output| {
        let mut input = File::open(src)?;
        io::copy(&mut input, output)?;
        output.set_permissions(permissions)?;
        Ok(())
    })
}

fn unique_capture_dir(root: &Path, key: &str) -> PathBuf {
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

fn store_capture(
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

fn now_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn preview_selective_normalized(
    normalized: &Path,
    changed: &[PathBuf],
    delete_files: &[PathBuf],
) -> Result<CapturePreview, HistoryError> {
    let mut files = BTreeSet::new();
    let mut added = BTreeSet::new();
    for rel in changed {
        validate_rel(rel)?;
        let path = normalized.join(rel);
        match fs::symlink_metadata(&path) {
            Ok(meta) if meta.is_file() && !meta.file_type().is_symlink() => {
                files.insert(rel.clone());
            }
            Ok(_) => {}
            Err(err) if err.kind() == ErrorKind::NotFound => {
                added.insert(rel.clone());
            }
            Err(err) => return Err(HistoryError::Io(err)),
        }
    }
    for rel in delete_files {
        validate_rel(rel)?;
        if let Ok(meta) = fs::symlink_metadata(normalized.join(rel))
            && meta.is_file()
            && !meta.file_type().is_symlink()
        {
            files.insert(rel.clone());
        }
    }
    let files: Vec<PathBuf> = files.into_iter().collect();
    let added: Vec<PathBuf> = added.into_iter().collect();
    let mut bytes = 0u64;
    for rel in &files {
        if let Ok(meta) = fs::symlink_metadata(normalized.join(rel))
            && meta.is_file()
        {
            bytes = bytes.saturating_add(meta.len());
        }
    }
    Ok(CapturePreview {
        files,
        added,
        dirs: Vec::new(),
        bytes,
        target_existed: true,
    })
}

/// Preview the selective-update snapshot size without writing anything.
pub fn preview_selective(
    target: &Path,
    changed: &[PathBuf],
    delete_files: &[PathBuf],
) -> Result<CapturePreview, HistoryError> {
    let normalized = normalized_target(target)?;
    preview_selective_normalized(&normalized, changed, delete_files)
}

/// Snapshot the files a selective update may replace or delete, plus the
/// paths it will newly add (removed again on rollback). Does nothing unless
/// history is enabled in `options`.
pub fn capture_selective(
    options: &HistoryOptions,
    target: &Path,
    changed: &[PathBuf],
    delete_files: &[PathBuf],
) -> Result<HistoryInfo, HistoryError> {
    let normalized = normalized_target(target)?;
    if !options.enabled {
        return Ok(HistoryInfo {
            state: HistoryState::empty(normalized, HistoryMode::Selective),
            stored_bytes: 0,
        });
    }
    let preview = preview_selective_normalized(&normalized, changed, delete_files)?;
    store_capture(
        &options.effective_root(),
        &normalized,
        HistoryMode::Selective,
        preview,
    )
}

fn walk_tree(
    root: &Path,
    dir: &Path,
    files: &mut Vec<PathBuf>,
    dirs: &mut Vec<PathBuf>,
) -> io::Result<()> {
    for item in fs::read_dir(dir)? {
        let item = item?;
        let path = item.path();
        let meta = fs::symlink_metadata(&path)?;
        if meta.file_type().is_symlink() {
            continue;
        }
        let rel = path
            .strip_prefix(root)
            .map_err(|_| io::Error::other("path escaped target root"))?
            .to_path_buf();
        if meta.is_dir() {
            dirs.push(rel);
            walk_tree(root, &path, files, dirs)?;
        } else if meta.is_file() {
            files.push(rel);
        }
    }
    Ok(())
}

fn preview_reinstall_normalized(normalized: &Path) -> Result<CapturePreview, HistoryError> {
    let mut files = Vec::new();
    let mut dirs = Vec::new();
    let mut target_existed = false;
    match fs::symlink_metadata(normalized) {
        Ok(meta) if meta.is_dir() && !meta.file_type().is_symlink() => {
            target_existed = true;
            walk_tree(normalized, normalized, &mut files, &mut dirs)?;
        }
        Ok(_) => {}
        Err(err) if err.kind() == ErrorKind::NotFound => {}
        Err(err) => return Err(HistoryError::Io(err)),
    }
    files.sort();
    dirs.sort();
    let mut bytes = 0u64;
    for rel in &files {
        if let Ok(meta) = fs::symlink_metadata(normalized.join(rel)) {
            bytes = bytes.saturating_add(meta.len());
        }
    }
    Ok(CapturePreview {
        files,
        added: Vec::new(),
        dirs,
        bytes,
        target_existed,
    })
}

/// Preview the full-tree snapshot size for a clean reinstall without writing.
pub fn preview_reinstall(target: &Path) -> Result<CapturePreview, HistoryError> {
    let normalized = normalized_target(target)?;
    preview_reinstall_normalized(&normalized)
}

/// Snapshot the entire previous target directory before a clean reinstall.
/// Does nothing unless history is enabled in `options`.
pub fn capture_reinstall(
    options: &HistoryOptions,
    target: &Path,
) -> Result<HistoryInfo, HistoryError> {
    let normalized = normalized_target(target)?;
    if !options.enabled {
        return Ok(HistoryInfo {
            state: HistoryState::empty(normalized, HistoryMode::Reinstall),
            stored_bytes: 0,
        });
    }
    let preview = preview_reinstall_normalized(&normalized)?;
    store_capture(
        &options.effective_root(),
        &normalized,
        HistoryMode::Reinstall,
        preview,
    )
}

fn dir_bytes(path: &Path) -> io::Result<u64> {
    let meta = match fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(err) if err.kind() == ErrorKind::NotFound => return Ok(0),
        Err(err) => return Err(err),
    };
    if meta.is_file() || meta.file_type().is_symlink() {
        return Ok(if meta.is_file() { meta.len() } else { 0 });
    }
    if !meta.is_dir() {
        return Ok(0);
    }
    let mut total = 0u64;
    for item in fs::read_dir(path)? {
        total = total.saturating_add(dir_bytes(&item?.path())?);
    }
    Ok(total)
}

fn remove_path(path: &Path) -> io::Result<()> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.is_dir() && !meta.file_type().is_symlink() => fs::remove_dir_all(path),
        Ok(_) => fs::remove_file(path),
        Err(err) if err.kind() == ErrorKind::NotFound => Ok(()),
        Err(err) => Err(err),
    }
}

fn is_entry_name(name: &str) -> bool {
    name.len() == KEY_LEN && name.bytes().all(|byte| byte.is_ascii_hexdigit())
}

fn load_info(entry: &Path, expected_target: &Path) -> Result<Option<HistoryInfo>, HistoryError> {
    let Some(state) = read_state(entry)? else {
        return Ok(None);
    };
    let normalized = normalized_target(expected_target)?;
    if state.target != normalized {
        return Err(HistoryError::TargetMismatch {
            expected: state.target.clone(),
            actual: normalized,
        });
    }
    let mut stored_bytes = 0u64;
    for rel in &state.files {
        let backup = backup_path(entry, rel);
        let meta = fs::symlink_metadata(&backup)?;
        if !meta.is_file() || meta.file_type().is_symlink() {
            return Err(HistoryError::InvalidState(format!(
                "missing backup file '{}'",
                rel.display()
            )));
        }
        stored_bytes = stored_bytes.saturating_add(meta.len());
    }
    Ok(Some(HistoryInfo {
        state,
        stored_bytes,
    }))
}

/// Look up the stored history entry for `target`.
pub fn lookup(root: &Path, target: &Path) -> Result<Option<HistoryInfo>, HistoryError> {
    let entry = entry_dir(root, target)?;
    match fs::symlink_metadata(&entry) {
        Ok(meta) if meta.is_dir() && !meta.file_type().is_symlink() => {
            load_info(&entry, target)
        }
        Ok(_) => Err(HistoryError::UnsafePath(entry)),
        Err(err) if err.kind() == ErrorKind::NotFound => Ok(None),
        Err(err) => Err(HistoryError::Io(err)),
    }
}

/// List all valid history entries under `root`, sorted by target path.
pub fn list(root: &Path) -> Result<Vec<HistoryInfo>, HistoryError> {
    let mut infos = Vec::new();
    let entries = match fs::read_dir(root) {
        Ok(entries) => entries,
        Err(err) if err.kind() == ErrorKind::NotFound => return Ok(infos),
        Err(err) => return Err(HistoryError::Io(err)),
    };
    for item in entries {
        let item = item?;
        let path = item.path();
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if name.starts_with('.') || !is_entry_name(name) {
            continue;
        }
        let meta = fs::symlink_metadata(&path)?;
        if !meta.is_dir() || meta.file_type().is_symlink() {
            continue;
        }
        let Ok(Some(state)) = read_state(&path) else {
            continue;
        };
        if state.target != normalized_target(&state.target)? {
            continue;
        }
        if let Ok(Some(info)) = load_info(&path, &state.target) {
            infos.push(info);
        }
    }
    infos.sort_by(|a, b| a.state.target.cmp(&b.state.target));
    Ok(infos)
}

/// Remove `root`'s entry for one target, or every valid entry when `target` is
/// `None`.
pub fn cleanup(root: &Path, target: Option<&Path>) -> Result<HistoryCleanup, HistoryError> {
    let mut report = HistoryCleanup::default();
    if let Some(target) = target {
        let normalized = normalized_target(target)?;
        let entry = entry_dir(root, &normalized)?;
        let meta = match fs::symlink_metadata(&entry) {
            Ok(meta) => meta,
            Err(err) if err.kind() == ErrorKind::NotFound => return Ok(report),
            Err(err) => return Err(HistoryError::Io(err)),
        };
        if !meta.is_dir() || meta.file_type().is_symlink() {
            return Err(HistoryError::UnsafePath(entry));
        }
        if let Some(state) = read_state(&entry)? {
            if state.target != normalized {
                return Err(HistoryError::TargetMismatch {
                    expected: state.target,
                    actual: normalized,
                });
            }
            let bytes = dir_bytes(&entry)?;
            fs::remove_dir_all(&entry)?;
            report.removed_entries += 1;
            report.bytes_freed = report.bytes_freed.saturating_add(bytes);
        } else {
            return Ok(report);
        }
        return Ok(report);
    }

    let entries = match fs::read_dir(root) {
        Ok(entries) => entries,
        Err(err) if err.kind() == ErrorKind::NotFound => return Ok(report),
        Err(err) => return Err(HistoryError::Io(err)),
    };
    let mut paths = Vec::new();
    for item in entries {
        let path = item?.path();
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if name.starts_with('.') || !is_entry_name(name) {
            continue;
        }
        let meta = match fs::symlink_metadata(&path) {
            Ok(meta) => meta,
            Err(err) if err.kind() == ErrorKind::NotFound => continue,
            Err(err) => return Err(HistoryError::Io(err)),
        };
        if !meta.is_dir() || meta.file_type().is_symlink() {
            continue;
        }
        let Ok(Some(state)) = read_state(&path) else {
            continue;
        };
        if state.target != normalized_target(&state.target)? {
            continue;
        }
        paths.push(path);
    }
    for path in paths {
        let bytes = dir_bytes(&path)?;
        fs::remove_dir_all(&path)?;
        report.removed_entries += 1;
        report.bytes_freed = report.bytes_freed.saturating_add(bytes);
    }
    Ok(report)
}

fn ensure_safe_parent(root: &Path, rel: &Path, create: bool) -> Result<PathBuf, HistoryError> {
    let components: Vec<Component<'_>> = rel.components().collect();
    if components.is_empty()
        || components
            .iter()
            .any(|component| !matches!(component, Component::Normal(_)))
    {
        return Err(HistoryError::UnsafePath(rel.to_path_buf()));
    }
    if !root.exists() && create {
        fs::create_dir_all(root)?;
    }
    let mut current = root.to_path_buf();
    for component in components.iter().take(components.len() - 1) {
        let Component::Normal(name) = component else {
            unreachable!("validated normal components");
        };
        current.push(name);
        match fs::symlink_metadata(&current) {
            Ok(meta) if meta.file_type().is_symlink() => {
                return Err(HistoryError::UnsafePath(rel.to_path_buf()));
            }
            Ok(meta) if meta.is_dir() => {}
            Ok(_) => return Err(HistoryError::UnsafePath(rel.to_path_buf())),
            Err(err) if err.kind() == ErrorKind::NotFound => {
                if create {
                    fs::create_dir(&current)?;
                } else {
                    return Ok(current);
                }
            }
            Err(err) => return Err(HistoryError::Io(err)),
        }
    }
    Ok(current)
}

fn validate_backup(entry: &Path, rel: &Path) -> Result<PathBuf, HistoryError> {
    validate_rel(rel)?;
    let src = backup_path(entry, rel);
    let meta = fs::symlink_metadata(&src)?;
    if !meta.is_file() || meta.file_type().is_symlink() {
        return Err(HistoryError::InvalidState(format!(
            "backup '{}' is not a regular file",
            rel.display()
        )));
    }
    Ok(src)
}

fn restore_file(entry: &Path, dest_root: &Path, rel: &Path) -> Result<u64, HistoryError> {
    let src = validate_backup(entry, rel)?;
    let size = fs::symlink_metadata(&src)?.len();
    let parent = ensure_safe_parent(dest_root, rel, true)?;
    let name = rel
        .file_name()
        .ok_or_else(|| HistoryError::UnsafePath(rel.to_path_buf()))?;
    copy_file_atomic(&src, &parent.join(name))?;
    Ok(size)
}

fn validate_rollback_state(entry: &Path, state: &HistoryState) -> Result<(), HistoryError> {
    validate_state(state)?;
    for rel in &state.files {
        validate_backup(entry, rel)?;
    }
    Ok(())
}

struct RollbackStageGuard {
    path: PathBuf,
    active: bool,
}

impl Drop for RollbackStageGuard {
    fn drop(&mut self) {
        if self.active {
            let _ = fs::remove_dir_all(&self.path);
        }
    }
}

fn rollback_reinstall(
    entry: &Path,
    normalized: &Path,
    state: &HistoryState,
    report: &mut RollbackReport,
) -> Result<(), HistoryError> {
    if !state.target_existed && state.files.is_empty() && state.dirs.is_empty() {
        remove_path(normalized)?;
        return Ok(());
    }
    let parent = normalized
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent)?;
    let name = normalized
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| HistoryError::UnsafePath(normalized.to_path_buf()))?;
    let stage_path = unique_capture_dir(parent, &format!("{name}.gameup-rollback"));
    fs::create_dir_all(&stage_path)?;
    let mut guard = RollbackStageGuard {
        path: stage_path.clone(),
        active: true,
    };
    for rel in &state.dirs {
        validate_rel(rel)?;
        fs::create_dir_all(stage_path.join(rel))?;
    }
    for rel in &state.files {
        report.bytes_restored = report
            .bytes_restored
            .saturating_add(restore_file(entry, &stage_path, rel)?);
        report.restored_files += 1;
    }

    let old_path = unique_capture_dir(parent, &format!("{name}.gameup-replaced"));
    let had_old = fs::symlink_metadata(normalized).is_ok();
    if had_old {
        fs::rename(normalized, &old_path)?;
    }
    if let Err(err) = fs::rename(&stage_path, normalized) {
        if had_old {
            let _ = fs::rename(&old_path, normalized);
        }
        return Err(HistoryError::Io(err));
    }
    guard.active = false;
    if had_old {
        remove_path(&old_path)?;
    }
    Ok(())
}

fn rollback_selective(
    entry: &Path,
    normalized: &Path,
    state: &HistoryState,
    report: &mut RollbackReport,
) -> Result<(), HistoryError> {
    for rel in &state.files {
        ensure_safe_parent(normalized, rel, false)?;
    }
    for rel in &state.added {
        ensure_safe_parent(normalized, rel, false)?;
    }
    // Restore old files first: every backup was validated before any change.
    for rel in &state.files {
        report.bytes_restored = report
            .bytes_restored
            .saturating_add(restore_file(entry, normalized, rel)?);
        report.restored_files += 1;
    }
    for rel in &state.added {
        validate_rel(rel)?;
        let parent = ensure_safe_parent(normalized, rel, false)?;
        let name = rel
            .file_name()
            .ok_or_else(|| HistoryError::UnsafePath(rel.clone()))?;
        let path = parent.join(name);
        match fs::symlink_metadata(&path) {
            Ok(meta) if meta.is_file() || meta.file_type().is_symlink() => {
                fs::remove_file(&path)?;
                report.removed_added += 1;
                crate::updater::prune_empty_dirs(normalized, path.parent());
            }
            Ok(_) => {}
            Err(err) if err.kind() == ErrorKind::NotFound => {}
            Err(err) => return Err(HistoryError::Io(err)),
        }
    }
    Ok(())
}

/// Restore the previous version recorded for `target`, then remove the entry.
pub fn rollback(root: &Path, target: &Path) -> Result<RollbackReport, HistoryError> {
    let normalized = normalized_target(target)?;
    let entry = entry_dir(root, &normalized)?;
    let Some(info) = load_info(&entry, &normalized)? else {
        return Err(HistoryError::Missing(normalized));
    };
    let HistoryInfo { state, .. } = info;
    validate_rollback_state(&entry, &state)?;
    let history_bytes = dir_bytes(&entry)?;
    let mut report = RollbackReport {
        history_bytes_freed: history_bytes,
        ..Default::default()
    };

    match state.mode {
        HistoryMode::Reinstall => rollback_reinstall(&entry, &normalized, &state, &mut report)?,
        HistoryMode::Selective => rollback_selective(&entry, &normalized, &state, &mut report)?,
    }

    remove_path(&entry)?;
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "gameup-history-unit-{}-{tag}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn selective_capture_and_rollback_handle_nested_paths() {
        let dir = temp_dir("nested");
        let target = dir.join("target");
        fs::create_dir_all(target.join("a/b")).unwrap();
        fs::write(target.join("a/b/old.txt"), b"old").unwrap();
        fs::write(target.join("keep.txt"), b"keep").unwrap();
        let root = dir.join("history");
        let options = HistoryOptions {
            enabled: true,
            root: Some(root.clone()),
        };
        capture_selective(
            &options,
            &target,
            &[PathBuf::from("a/b/old.txt"), PathBuf::from("a/new.txt")],
            &[],
        )
        .unwrap();
        // Simulate the update.
        fs::write(target.join("a/b/old.txt"), b"bad").unwrap();
        fs::write(target.join("a/new.txt"), b"new").unwrap();

        let info = lookup(&root, &target).unwrap().unwrap();
        assert_eq!(info.stored_bytes, 3);
        assert_eq!(info.state.added, vec![PathBuf::from("a/new.txt")]);
        let report = rollback(&root, &target).unwrap();
        assert_eq!(report.restored_files, 1);
        assert_eq!(report.removed_added, 1);
        assert_eq!(fs::read(target.join("a/b/old.txt")).unwrap(), b"old");
        assert!(!target.join("a/new.txt").exists());
        assert!(lookup(&root, &target).unwrap().is_none());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn disabled_capture_writes_nothing() {
        let dir = temp_dir("disabled");
        let target = dir.join("target");
        fs::create_dir_all(&target).unwrap();
        fs::write(target.join("old.txt"), b"old").unwrap();
        let root = dir.join("history");
        let options = HistoryOptions {
            enabled: false,
            root: Some(root.clone()),
        };
        capture_selective(
            &options,
            &target,
            &[PathBuf::from("old.txt")],
            &[],
        )
        .unwrap();
        capture_reinstall(&options, &target).unwrap();
        assert!(!root.exists());

        let _ = fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn rollback_preserves_executable_permissions() {
        use std::os::unix::fs::PermissionsExt;

        let dir = temp_dir("permissions");
        let target = dir.join("target");
        fs::create_dir_all(&target).unwrap();
        let script = target.join("run.sh");
        fs::write(&script, b"#!/bin/sh\necho old\n").unwrap();
        fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
        let root = dir.join("history");
        let options = HistoryOptions {
            enabled: true,
            root: Some(root.clone()),
        };
        capture_selective(&options, &target, &[PathBuf::from("run.sh")], &[]).unwrap();
        fs::write(&script, b"new").unwrap();
        fs::set_permissions(&script, fs::Permissions::from_mode(0o644)).unwrap();

        rollback(&root, &target).unwrap();
        let mode = fs::metadata(&script).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o755);
        assert_eq!(fs::read(&script).unwrap(), b"#!/bin/sh\necho old\n");

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn cleanup_ignores_unrelated_lookalike_entries() {
        let dir = temp_dir("cleanup-ignore");
        let root = dir.join("history");
        fs::create_dir_all(root.join("0123456789abcdef0123456789abcdef01234567")).unwrap();
        fs::write(
            root.join("0123456789abcdef0123456789abcdef01234567/keep.txt"),
            b"not history",
        )
        .unwrap();
        let report = cleanup(&root, None).unwrap();
        assert_eq!(report.removed_entries, 0);
        assert!(root
            .join("0123456789abcdef0123456789abcdef01234567/keep.txt")
            .exists());

        let _ = fs::remove_dir_all(&dir);
    }
}
