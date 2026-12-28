//! Manifest-to-plan conversion, archive preparation, and safe orphan deletion.

use super::*;

pub(super) fn into_slice(manifest: &DiffManifest) -> Vec<PlannedChange> {
    manifest
        .changed
        .iter()
        .map(|c| PlannedChange {
            path: c.local_path.clone(),
            archive_name: c.entry.filename.clone(),
            reason: c.reason,
            compressed_size: c.entry.compressed_size,
            uncompressed_size: c.entry.uncompressed_size,
            old_size: c.old_size(),
            crc32: c.entry.crc32,
        })
        .collect()
}

pub(super) fn space_ops_from_manifest(manifest: &DiffManifest, changed: &[PlannedChange]) -> Vec<SpaceOp> {
    let mut ops: Vec<SpaceOp> = changed
        .iter()
        .map(|c| SpaceOp::Write {
            old_size: c.old_size,
            new_size: c.uncompressed_size,
        })
        .collect();
    for &old_size in &manifest.delete_list.sizes {
        ops.push(SpaceOp::Delete { old_size });
    }
    ops
}

/// Build a UI-friendly plan summary from a diff manifest.
pub(crate) fn plan_from_manifest(
    archive_len: u64,
    total_archive_entries: usize,
    manifest: &DiffManifest,
) -> PlanSummary {
    let changed = into_slice(manifest);
    let changed_compressed_bytes = changed.iter().map(|c| c.compressed_size).sum();
    let changed_uncompressed_bytes = changed.iter().map(|c| c.uncompressed_size).sum();
    let ops = space_ops_from_manifest(manifest, &changed);
    let disk_accounting = disk::account_space(&ops, 0);
    let required_disk_bytes = disk::required_free_bytes(disk_accounting, false);
    PlanSummary {
        archive_size: archive_len,
        total_archive_entries,
        changed,
        unchanged_count: manifest.unchanged_count,
        skipped_count: manifest.skipped_count,
        delete_files: manifest.delete_list.files.clone(),
        kept_files: Vec::new(),
        detected_prefix: None,
        changed_compressed_bytes,
        changed_uncompressed_bytes,
        required_disk_bytes,
        disk_accounting,
        work_disk_bytes: 0,
        history_enabled: false,
        history_bytes: 0,
        free_disk_bytes: None,
        disk_total_bytes: None,
        filters: FilterOptions::default(),
        archive_sha256: None,
    }
}

pub(super) fn diff_options(options: &SelectiveOptions) -> DiffOptions {
    DiffOptions {
        include_prefix: options.include_prefix.clone(),
        compute_delete_list: options.delete_orphans,
        filters: options.filters.clone(),
    }
}

/// Paths that an optional rollback history must preserve for this update:
/// changed entries, scheduled orphan deletions, and the manifest if enabled.
pub(crate) fn history_paths(
    manifest: &DiffManifest,
    use_manifest: bool,
) -> (Vec<PathBuf>, Vec<PathBuf>) {
    let mut changed: Vec<PathBuf> = manifest
        .changed
        .iter()
        .map(|change| change.local_path.clone())
        .collect();
    if use_manifest {
        changed.push(PathBuf::from(crate::manifest::MANIFEST_FILENAME));
    }
    (changed, manifest.delete_list.files.clone())
}

/// Parse the tail/central directory and diff, without modifying the game dir.
pub(super) fn prepare<R: Read + Seek>(
    reader: &mut R,
    archive_len: u64,
    game_dir: &Path,
    options: &SelectiveOptions,
    work_dir: Option<&Path>,
    progress: &Progress,
) -> Result<(ZipArchive, DiffManifest, PlanSummary), UpdateError> {
    progress.emit(&UpdateEvent::ParsingArchive);
    let archive = ZipArchive::parse_tail(reader, archive_len)?;
    let names: Vec<&str> = archive
        .entries
        .iter()
        .map(|entry| entry.filename.as_str())
        .collect();
    let resolved_prefix = diff::resolve_archive_prefix(options.include_prefix.as_deref(), &names);
    let detected_prefix = if options.include_prefix.is_none() {
        resolved_prefix.clone()
    } else {
        None
    };
    let mut effective_options = options.clone();
    effective_options.include_prefix = resolved_prefix;
    let mut manifest = diff::diff_archive(
        &archive.entries,
        game_dir,
        &diff_options(&effective_options),
    )?;
    let (to_delete, kept_files) =
        diff::partition_delete_list(&manifest.delete_list, &options.deletion.keep_files);
    manifest.delete_list = to_delete;
    let mut plan = plan_from_manifest(archive_len, archive.entries.len(), &manifest);
    plan.kept_files = kept_files;
    plan.detected_prefix = detected_prefix;
    plan.filters = options.filters.clone();
    if let Some(wd) = work_dir
        && disk::same_filesystem(wd, game_dir)
    {
        let work_bytes = plan.changed_compressed_bytes;
        let ops = space_ops_from_manifest(&manifest, &plan.changed);
        plan.work_disk_bytes = work_bytes;
        plan.disk_accounting = disk::account_space(&ops, work_bytes);
    }
    if options.history.enabled {
        let (changed_paths, delete_files) = history_paths(&manifest, options.use_manifest);
        let preview =
            history::preview_selective(game_dir, &changed_paths, &delete_files)?;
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
    progress.emit(&UpdateEvent::Plan(plan.clone()));
    if !plan.delete_files.is_empty() {
        progress.emit(&UpdateEvent::DeletionWarning {
            files: plan.delete_files.clone(),
        });
    }
    Ok((archive, manifest, plan))
}

pub(super) fn delete_orphans(
    game_dir: &Path,
    files: &[PathBuf],
    progress: &Progress,
) -> Result<usize, UpdateError> {
    let mut deleted = 0usize;
    for rel in files {
        if !diff::is_safe_relative_path(rel) {
            return Err(UpdateError::UnsafeDeletePath(rel.clone()));
        }
        let path = game_dir.join(rel);
        match fs::symlink_metadata(&path) {
            Ok(meta) if meta.is_file() || meta.file_type().is_symlink() => {
                fs::remove_file(&path)?;
                deleted += 1;
                progress.emit(&UpdateEvent::FileDeleted { path: rel.clone() });
                prune_empty_dirs(game_dir, path.parent());
            }
            _ => {}
        }
    }
    Ok(deleted)
}
