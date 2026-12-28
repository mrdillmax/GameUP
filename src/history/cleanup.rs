//! History lookup, listing, size accounting, and cleanup.

use super::store::{backup_path, normalized_target, read_state};
use super::*;

pub(super) fn dir_bytes(path: &Path) -> io::Result<u64> {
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

pub(super) fn remove_path(path: &Path) -> io::Result<()> {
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

pub(super) fn load_info(entry: &Path, expected_target: &Path) -> Result<Option<HistoryInfo>, HistoryError> {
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
