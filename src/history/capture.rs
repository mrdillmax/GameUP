//! Selective and reinstall capture previews and snapshots.

use super::store::{normalized_target, store_capture, validate_rel};
use super::*;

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
