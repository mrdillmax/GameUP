//! Reinstall planning/diffing against the installed target.

use super::apply::{add_dir_and_ancestors, add_missing_ancestors, dir_total_bytes};
use super::format::{detect_format, validate_volume_set};
use super::list::{list_archive, listed_to_zip_entry};
use super::*;

pub fn plan_reinstall(
    archive: &Path,
    game_dir: &Path,
    options: &ReinstallOptions,
) -> Result<ReinstallPlan, ReinstallError> {
    validate_volume_set(archive)?;
    let format = detect_format(archive)?;
    plan_reinstall_with_format(archive, format, game_dir, options)
}

pub(super) fn plan_reinstall_with_format(
    archive: &Path,
    format: ArchiveFormat,
    game_dir: &Path,
    options: &ReinstallOptions,
) -> Result<ReinstallPlan, ReinstallError> {
    let listed = list_archive(archive, &options.tools)?;
    let archive_size = fs::metadata(archive)?.len();
    let total_entries = listed.len();
    let total_uncompressed = listed.iter().filter(|e| !e.is_dir).map(|e| e.size).sum();
    let zip_entries: Vec<ZipEntry> = listed
        .iter()
        .filter(|e| !e.is_dir)
        .map(listed_to_zip_entry)
        .collect();
    let names: Vec<&str> = zip_entries
        .iter()
        .map(|entry| entry.filename.as_str())
        .collect();
    let resolved_prefix = diff::resolve_archive_prefix(options.include_prefix.as_deref(), &names);
    let detected_prefix = if options.include_prefix.is_none() {
        resolved_prefix.clone()
    } else {
        None
    };
    let matcher = options.filters.matcher()?;
    let mut filtered_preserved = Vec::new();
    let mut filtered_files = Vec::new();
    let mut filtered_dirs = Vec::new();
    let mut allowed_dirs: BTreeSet<PathBuf> = BTreeSet::new();
    let mut installed_bytes = 0u64;
    for entry in listed.iter().filter(|e| e.is_dir) {
        let trimmed = entry.path.trim_end_matches(['/', '\\']);
        if trimmed.is_empty() {
            continue;
        }
        let Some(rel) = diff::map_entry_path(trimmed, resolved_prefix.as_deref())? else {
            continue;
        };
        if matcher.allows(&rel) {
            add_dir_and_ancestors(&mut allowed_dirs, &rel);
        } else {
            filtered_dirs.push(rel);
        }
    }
    for entry in &zip_entries {
        let Some(rel) = diff::map_entry_path(&entry.filename, resolved_prefix.as_deref())? else {
            continue;
        };
        if matcher.allows(&rel) {
            installed_bytes = installed_bytes.saturating_add(entry.uncompressed_size);
            if let Some(parent) = rel.parent() {
                add_dir_and_ancestors(&mut allowed_dirs, parent);
            }
        } else {
            if let Ok(meta) = fs::symlink_metadata(game_dir.join(&rel))
                && (meta.is_file() || meta.file_type().is_symlink())
            {
                filtered_preserved.push(rel.clone());
            }
            filtered_files.push(rel);
        }
    }
    // Remove every filtered-out file and every directory that is neither an
    // explicit allowed directory nor a parent of an allowed file.
    let mut removal: BTreeSet<PathBuf> = BTreeSet::new();
    for rel in &filtered_files {
        removal.insert(rel.clone());
        add_missing_ancestors(&mut removal, rel.parent(), &allowed_dirs);
    }
    for dir in &filtered_dirs {
        add_missing_ancestors(&mut removal, Some(dir), &allowed_dirs);
    }
    let filtered_out_paths: Vec<PathBuf> = removal.into_iter().collect();
    let mut manifest = diff::diff_archive(
        &zip_entries,
        game_dir,
        &DiffOptions {
            include_prefix: resolved_prefix,
            compute_delete_list: true,
            filters: options.filters.clone(),
        },
    )?;
    let (to_delete, kept_files) =
        diff::partition_delete_list(&manifest.delete_list, &options.deletion.keep_files);
    manifest.delete_list = to_delete;
    let mut plan = crate::updater::plan_from_manifest(archive_size, zip_entries.len(), &manifest);
    plan.kept_files = kept_files;
    plan.detected_prefix = detected_prefix;
    plan.filters = options.filters.clone();
    let kept_bytes: u64 = plan
        .kept_files
        .iter()
        .chain(&filtered_preserved)
        .filter_map(|rel| fs::symlink_metadata(game_dir.join(rel)).ok())
        .filter(|m| m.is_file())
        .map(|m| m.len())
        .sum();
    let removed_existing_bytes = dir_total_bytes(game_dir).saturating_sub(kept_bytes);
    let net_change = i128::from(installed_bytes) - i128::from(removed_existing_bytes);
    plan.disk_accounting = DiskAccounting {
        net_change_bytes: net_change.clamp(i128::from(i64::MIN), i128::from(i64::MAX)) as i64,
        // Staging is extracted next to the game folder before old install removal.
        temporary_peak_bytes: total_uncompressed,
        // Low-space mode removes the old install before extracting.
        low_space_peak_bytes: net_change.max(0).min(i128::from(u64::MAX)) as u64,
    };
    if options.history.enabled {
        let preview = history::preview_reinstall(game_dir)?;
        plan.history_enabled = true;
        plan.history_bytes = preview.bytes;
        if disk::same_filesystem(&options.history.effective_root(), game_dir) {
            plan.disk_accounting =
                disk::add_persistent_bytes(plan.disk_accounting, preview.bytes);
        }
    }
    plan.required_disk_bytes =
        disk::required_free_bytes(plan.disk_accounting, options.disk.low_space_mode);
    if let Some(space) = disk::disk_space_for_path(game_dir) {
        plan.free_disk_bytes = Some(space.available);
        plan.disk_total_bytes = Some(space.total);
    }
    if let Some(avail) = options.disk.available_space_override {
        plan.free_disk_bytes = Some(avail);
    }
    Ok(ReinstallPlan {
        format,
        plan,
        total_entries,
        total_uncompressed,
        archive_size,
        reason: format.reinstall_reason().to_string(),
        filtered_preserved,
        filtered_out_paths,
    })
}
