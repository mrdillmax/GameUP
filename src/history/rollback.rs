//! Validated atomic rollback for selective updates and full reinstalls.

use super::cleanup::{dir_bytes, load_info};
use super::store::{
    backup_path, copy_file_atomic, entry_dir, normalized_target, unique_capture_dir,
    validate_rel, validate_state,
};
use super::*;
use crate::fsutil::remove_path_if_exists;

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
        remove_path_if_exists(normalized)?;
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
        remove_path_if_exists(&old_path)?;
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

    remove_path_if_exists(&entry)?;
    Ok(report)
}
