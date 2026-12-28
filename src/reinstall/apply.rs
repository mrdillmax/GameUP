//! Staging extraction, kept-file preservation, and atomic target swap.

use super::format::{arg, run_tool, tool_name, validate_volume_set};
use super::list::{list_archive, listed_to_zip_entry, normalized_prefix};
use super::plan::plan_reinstall_with_format;
use super::*;

struct StagingGuard {
    path: PathBuf,
    active: bool,
}

impl Drop for StagingGuard {
    fn drop(&mut self) {
        if self.active {
            let _ = fs::remove_dir_all(&self.path);
        }
    }
}

pub(super) fn dir_total_bytes(dir: &Path) -> u64 {
    if !dir.is_dir() {
        return 0;
    }
    let mut total = 0u64;
    let Ok(entries) = fs::read_dir(dir) else {
        return 0;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        if ft.is_dir() {
            total = total.saturating_add(dir_total_bytes(&path));
        } else if ft.is_file()
            && let Ok(meta) = entry.metadata()
        {
            total = total.saturating_add(meta.len());
        }
    }
    total
}

fn normalize_game_dir(game_dir: &Path) -> std::io::Result<PathBuf> {
    if game_dir.exists() {
        game_dir.canonicalize()
    } else {
        std::path::absolute(game_dir)
    }
}

fn remove_existing_target(game_dir: &Path) -> std::io::Result<()> {
    match fs::symlink_metadata(game_dir) {
        Ok(meta) => {
            if meta.is_dir() && !meta.file_type().is_symlink() {
                fs::remove_dir_all(game_dir)
            } else {
                fs::remove_file(game_dir)
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
    }
}

pub(super) fn add_dir_and_ancestors(dirs: &mut BTreeSet<PathBuf>, dir: &Path) {
    for ancestor in dir.ancestors() {
        if ancestor.as_os_str().is_empty() {
            break;
        }
        dirs.insert(ancestor.to_path_buf());
    }
}

pub(super) fn add_missing_ancestors(
    removal: &mut BTreeSet<PathBuf>,
    dir: Option<&Path>,
    allowed: &BTreeSet<PathBuf>,
) {
    let Some(mut current) = dir else {
        return;
    };
    while !current.as_os_str().is_empty() {
        if allowed.contains(current) {
            break;
        }
        removal.insert(current.to_path_buf());
        current = match current.parent() {
            Some(parent) => parent,
            None => break,
        };
    }
}

fn move_kept_files(
    src_root: &Path,
    dst_root: &Path,
    kept: &[PathBuf],
) -> Result<(), ReinstallError> {
    let mut moved = Vec::new();
    for rel in kept {
        if !diff::is_safe_relative_path(rel) {
            for moved_rel in moved.iter().rev() {
                let _ = fs::rename(dst_root.join(moved_rel), src_root.join(moved_rel));
            }
            return Err(ReinstallError::UnsafePath(rel.clone()));
        }
        let src = src_root.join(rel);
        if fs::symlink_metadata(&src).is_ok() {
            let dst = dst_root.join(rel);
            if let Some(parent) = dst.parent()
                && let Err(source) = fs::create_dir_all(parent)
            {
                for moved_rel in moved.iter().rev() {
                    let _ = fs::rename(dst_root.join(moved_rel), src_root.join(moved_rel));
                }
                return Err(ReinstallError::Io(source));
            }
            if let Err(source) = fs::rename(&src, &dst) {
                for moved_rel in moved.iter().rev() {
                    let _ = fs::rename(dst_root.join(moved_rel), src_root.join(moved_rel));
                }
                return Err(ReinstallError::Io(source));
            }
            moved.push(rel.clone());
        }
    }
    Ok(())
}

fn copy_kept_files(
    src_root: &Path,
    dst_root: &Path,
    kept: &[PathBuf],
) -> Result<(), ReinstallError> {
    for rel in kept {
        if !diff::is_safe_relative_path(rel) {
            return Err(ReinstallError::UnsafePath(rel.clone()));
        }
        let src = src_root.join(rel);
        if fs::symlink_metadata(&src).is_ok() {
            let dst = dst_root.join(rel);
            if let Some(parent) = dst.parent() {
                fs::create_dir_all(parent)?;
            }
            let meta = fs::symlink_metadata(&src)?;
            if meta.file_type().is_symlink() {
                copy_symlink(&src, &dst)?;
            } else {
                fs::copy(&src, &dst)?;
            }
        }
    }
    Ok(())
}

fn copy_symlink(src: &Path, dst: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(fs::read_link(src)?, dst)
    }
    #[cfg(not(unix))]
    {
        fs::copy(src, dst).map(|_| ())
    }
}

/// Full reinstall: in default atomic mode, extract the entire archive into a
/// staging folder next to the game folder, verify extraction succeeded, delete
/// the old game folder and move the new tree into place (leaving the old install
/// untouched on any failure before deletion). In confirmed `low_space_mode`,
/// the old game folder is removed before extraction so only roughly the net
/// change in disk space is needed (non-atomic).
pub fn reinstall_archive(
    archive: &Path,
    game_dir: &Path,
    options: &ReinstallOptions,
    progress: &Progress,
) -> Result<ReinstallReport, ReinstallError> {
    validate_volume_set(archive)?;
    let format = detect_format(archive)?;
    let plan = plan_reinstall_with_format(archive, format, game_dir, options)?;
    let mut effective_options = options.clone();
    if effective_options.include_prefix.is_none() {
        effective_options.include_prefix = plan.plan.detected_prefix.clone();
    }
    let options = &effective_options;
    progress.emit(&UpdateEvent::ReinstallPlanned {
        plan: plan.plan.clone(),
        format: format.label().to_string(),
        reason: plan.reason.clone(),
    });
    if !plan.plan.delete_files.is_empty() {
        progress.emit(&UpdateEvent::DeletionWarning {
            files: plan.plan.delete_files.clone(),
        });
    }
    diff::enforce_deletion_confirmation(&plan.plan.delete_files, options.deletion.confirm_delete)?;
    disk::enforce_budget(
        plan.plan.free_disk_bytes,
        plan.plan.disk_accounting,
        &options.disk,
    )?;
    if options.history.enabled {
        history::capture_reinstall(&options.history, game_dir)?;
    }

    let game_dir = normalize_game_dir(game_dir)?;
    let name = game_dir
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| {
            ReinstallError::Unsupported(format!(
                "game directory '{}' has no usable folder name",
                game_dir.display()
            ))
        })?
        .to_string();
    let parent = game_dir
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."))
        .to_path_buf();
    fs::create_dir_all(&parent)?;
    let staging = parent.join(format!(".{name}.gameup-staging-{}", std::process::id()));
    if staging.exists() {
        fs::remove_dir_all(&staging)?;
    }
    fs::create_dir_all(&staging)?;
    let mut guard = StagingGuard {
        path: staging.clone(),
        active: true,
    };

    let mut preserve_files: Vec<PathBuf> = plan.plan.kept_files.clone();
    for rel in &plan.filtered_preserved {
        if !preserve_files.contains(rel) {
            preserve_files.push(rel.clone());
        }
    }

    let mut kept_staging_guard: Option<StagingGuard> = None;
    if options.disk.low_space_mode {
        // Non-atomic low-space mode: preserve kept files in a sibling dir,
        // then remove the old install before extracting.
        if !preserve_files.is_empty() {
            let kept_dir = parent.join(format!(".{name}.gameup-kept-{}", std::process::id()));
            if kept_dir.exists() {
                fs::remove_dir_all(&kept_dir)?;
            }
            fs::create_dir_all(&kept_dir)?;
            kept_staging_guard = Some(StagingGuard {
                path: kept_dir.clone(),
                active: true,
            });
            move_kept_files(&game_dir, &kept_dir, &preserve_files)?;
        }
        remove_existing_target(&game_dir)?;
    }

    progress.emit(&UpdateEvent::ExtractStarted {
        total_entries: plan.total_entries,
        total_bytes: plan.total_uncompressed,
    });

    // --- Extract the whole archive into staging --------------------------
    let out = run_tool(
        &options.tools.seven_zip,
        &[
            arg("x"),
            arg("-y"),
            arg("-bd"),
            arg("-bso0"),
            arg("-bsp0"),
            arg("-spd"),
            arg(format!("-o{}", staging.display())),
            arg("--"),
            archive.as_os_str().to_os_string(),
        ],
    )?;
    if !out.status.success() {
        return Err(ReinstallError::ToolFailed {
            tool: tool_name(&options.tools.seven_zip),
            code: out.status.code(),
            stderr: String::from_utf8_lossy(&out.stderr).trim().to_string(),
        });
    }

    // Locate the extracted content root.
    let prefix = normalized_prefix(options.include_prefix.as_deref());
    let content = match &prefix {
        Some(rel) => {
            let root = staging.join(rel);
            if !root.is_dir() {
                return Err(ReinstallError::UnexpectedOutput(format!(
                    "extracted archive does not contain the folder '{rel}' (required by --prefix)"
                )));
            }
            root
        }
        None => staging.clone(),
    };

    // Filtered-out archive entries were extracted into staging for the tool's
    // convenience; remove them (and now-unused directories) so the swap
    // installs only matching entries while preserving allowed directories.
    for rel in &plan.filtered_out_paths {
        let path = content.join(rel);
        match fs::symlink_metadata(&path) {
            Ok(meta) if meta.is_file() || meta.file_type().is_symlink() => {
                fs::remove_file(&path)?;
            }
            _ => {}
        }
    }
    let mut filtered_dirs: Vec<&PathBuf> = plan
        .filtered_out_paths
        .iter()
        .filter(|rel| {
            matches!(
                fs::symlink_metadata(content.join(rel)),
                Ok(meta) if meta.is_dir() && !meta.file_type().is_symlink()
            )
        })
        .collect();
    filtered_dirs.sort_by_key(|rel| std::cmp::Reverse(rel.components().count()));
    for rel in filtered_dirs {
        let _ = fs::remove_dir(content.join(rel));
    }

    // --- Preserve kept files & swap: delete old install, move new tree ---
    if let Some(ref mut kept_guard) = kept_staging_guard {
        move_kept_files(&kept_guard.path, &content, &preserve_files)?;
    } else if !preserve_files.is_empty() {
        // Default atomic mode copies kept files into the completed staging
        // tree, never removing them from the live install before the swap.
        copy_kept_files(&game_dir, &content, &preserve_files)?;
    }
    remove_existing_target(&game_dir)?;
    if let Err(e) = fs::rename(&content, &game_dir) {
        return Err(ReinstallError::Io(e));
    }
    if let Some(mut kept_guard) = kept_staging_guard {
        let _ = fs::remove_dir_all(&kept_guard.path);
        kept_guard.active = false;
    }
    guard.active = content == staging;
    if content != staging {
        let _ = fs::remove_dir_all(&staging);
    }
    guard.active = false;

    for path in &preserve_files {
        progress.emit(&UpdateEvent::FileKept { path: path.clone() });
    }

    if options.use_manifest {
        let listed = list_archive(archive, &options.tools)?;
        let zip_entries: Vec<ZipEntry> = listed
            .iter()
            .filter(|e| !e.is_dir)
            .map(listed_to_zip_entry)
            .collect();
        let install_manifest = diff::build_install_manifest(
            &zip_entries,
            options.include_prefix.as_deref(),
            &options.filters,
        )?;
        install_manifest.save(&game_dir)?;
    }

    progress.emit(&UpdateEvent::ReinstallComplete {
        extracted_entries: plan.total_entries,
        total_bytes: plan.total_uncompressed,
    });

    Ok(ReinstallReport {
        extracted_entries: plan.total_entries,
        extracted_bytes: plan.total_uncompressed,
        files_kept: preserve_files,
        plan,
    })
}
