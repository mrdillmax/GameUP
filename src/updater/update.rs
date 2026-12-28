//! Selective update execution for local readers and torrent sources.

use super::atomic::write_entry_atomic;
use super::plan::history_paths;
use super::plan::{delete_orphans, prepare};
use super::*;

/// Selective update from any random-access source of the archive bytes.
/// Reads trigger whatever transfers are needed; the game folder is only
/// modified after the plan is computed, file by file (atomically in default
/// mode, or in-place after removing old files in low-space mode).
pub fn selective_update_from_reader<R: Read + Seek>(
    reader: &mut R,
    archive_len: u64,
    game_dir: &Path,
    options: &SelectiveOptions,
    progress: &Progress,
) -> Result<UpdateReport, UpdateError> {
    selective_update_from_reader_with_work(
        reader,
        archive_len,
        game_dir,
        options,
        None,
        None,
        progress,
    )
}

pub(super) fn cancelled(cancel: Option<&AtomicBool>) -> bool {
    cancel.is_some_and(|flag| flag.load(Ordering::Relaxed))
}

pub(super) fn reader_io_error(cancel: Option<&AtomicBool>, err: std::io::Error) -> UpdateError {
    if cancelled(cancel) {
        UpdateError::Interrupted
    } else {
        UpdateError::Io(err)
    }
}

pub(super) fn open_reader(
    spec: TorrentSourceSpec,
    config: TorrentConfig,
) -> Result<TorrentReader, UpdateError> {
    TorrentReader::open(spec, config).map_err(|err| match err {
        TorrentError::Interrupted => UpdateError::Interrupted,
        other => UpdateError::Torrent(other),
    })
}

pub(super) fn resume_location(reader: &TorrentReader) -> Option<(std::path::PathBuf, String)> {
    reader
        .resume_location()
        .map(|(root, key)| (root.to_path_buf(), key.to_string()))
}

pub(super) fn discard_resume(location: Option<(std::path::PathBuf, String)>) -> Result<(), UpdateError> {
    if let Some((root, key)) = location {
        crate::resume::discard(&root, &key)?;
    }
    Ok(())
}

pub(super) fn selective_update_from_reader_with_work<R: Read + Seek>(
    reader: &mut R,
    archive_len: u64,
    game_dir: &Path,
    options: &SelectiveOptions,
    work_dir: Option<&Path>,
    cancel: Option<&AtomicBool>,
    progress: &Progress,
) -> Result<UpdateReport, UpdateError> {
    let result = selective_update_inner(
        reader, archive_len, game_dir, options, work_dir, cancel, progress,
    );
    match result {
        Err(_) if cancelled(cancel) => Err(UpdateError::Interrupted),
        Err(UpdateError::Torrent(TorrentError::Interrupted)) => Err(UpdateError::Interrupted),
        other => other,
    }
}

pub(super) fn selective_update_inner<R: Read + Seek>(
    reader: &mut R,
    archive_len: u64,
    game_dir: &Path,
    options: &SelectiveOptions,
    work_dir: Option<&Path>,
    cancel: Option<&AtomicBool>,
    progress: &Progress,
) -> Result<UpdateReport, UpdateError> {
    if cancelled(cancel) {
        return Err(UpdateError::Interrupted);
    }
    let (archive, manifest, plan) =
        prepare(reader, archive_len, game_dir, options, work_dir, progress)?;
    diff::enforce_deletion_confirmation(&plan.delete_files, options.deletion.confirm_delete)?;
    disk::enforce_budget(plan.free_disk_bytes, plan.disk_accounting, &options.disk)?;
    if options.history.enabled {
        let (changed_paths, delete_files) = history_paths(&manifest, options.use_manifest);
        history::capture_selective(
            &options.history,
            game_dir,
            &changed_paths,
            &delete_files,
        )?;
    }

    let total = manifest.changed.len();
    let mut files_written = 0usize;
    let mut bytes_written = 0u64;
    let mut files_deleted = 0usize;

    if options.disk.low_space_mode {
        // Non-atomic low-space path: delete orphans up front and remove each
        // replaced file before writing its replacement.
        files_deleted += delete_orphans(game_dir, &manifest.delete_list.files, progress)?;
    }

    for (index, change) in manifest.changed.iter().enumerate() {
        if cancelled(cancel) {
            return Err(UpdateError::Interrupted);
        }
        let mut entry = change.entry.clone();
        progress.emit(&UpdateEvent::FileStarted {
            index,
            total,
            path: change.local_path.clone(),
            compressed_size: entry.compressed_size,
            uncompressed_size: entry.uncompressed_size,
        });
        if !entry.header_verified {
            ziparch::resolve_local_header(reader, &mut entry, archive_len).map_err(|e| {
                UpdateError::FileFailed {
                    path: change.local_path.clone(),
                    message: e.to_string(),
                }
            })?;
        }
        let target = game_dir.join(&change.local_path);
        if options.disk.low_space_mode
            && let Ok(meta) = fs::symlink_metadata(&target)
            && (meta.is_file() || meta.file_type().is_symlink())
        {
            fs::remove_file(&target)?;
        }
        write_entry_atomic(reader, &entry, &target, &change.local_path)?;
        files_written += 1;
        bytes_written += entry.uncompressed_size;
        progress.emit(&UpdateEvent::FileFinished {
            index,
            total,
            path: change.local_path.clone(),
            uncompressed_size: entry.uncompressed_size,
        });
    }

    if cancelled(cancel) {
        return Err(UpdateError::Interrupted);
    }

    if !options.disk.low_space_mode {
        // Orphaned files are deleted only after every archive entry was written.
        files_deleted += delete_orphans(game_dir, &manifest.delete_list.files, progress)?;
    }

    for path in &plan.kept_files {
        progress.emit(&UpdateEvent::FileKept { path: path.clone() });
    }

    if options.use_manifest {
        let effective_prefix = options
            .include_prefix
            .as_deref()
            .or(plan.detected_prefix.as_deref());
        let install_manifest = diff::build_install_manifest(
            &archive.entries,
            effective_prefix,
            &options.filters,
        )?;
        install_manifest.save(game_dir)?;
    }

    let report = UpdateReport {
        files_kept: plan.kept_files.clone(),
        plan,
        files_written,
        files_deleted,
        bytes_written,
        torrent: None,
    };
    progress.emit(&UpdateEvent::Complete(report.clone()));
    Ok(report)
}

/// Plan a selective update from a local archive file without modifying anything.
pub fn plan_from_local_archive(
    archive_path: &Path,
    game_dir: &Path,
    options: &SelectiveOptions,
    progress: &Progress,
) -> Result<PlanResult, UpdateError> {
    ziparch::reject_solid_archive(archive_path)?;
    let mut file = File::open(archive_path)?;
    let len = file.seek(SeekFrom::End(0))?;
    let (_archive, _manifest, plan) = prepare(&mut file, len, game_dir, options, None, progress)?;
    Ok(PlanResult {
        plan,
        torrent: None,
    })
}

/// Selective update from a local `.zip` file, reading only the needed byte
/// ranges from disk (no network involved).
pub fn selective_update_from_archive(
    archive_path: &Path,
    game_dir: &Path,
    options: &SelectiveOptions,
    progress: &Progress,
) -> Result<UpdateReport, UpdateError> {
    ziparch::reject_solid_archive(archive_path)?;
    let mut file = File::open(archive_path)?;
    let len = file.seek(SeekFrom::End(0))?;
    selective_update_from_reader(&mut file, len, game_dir, options, progress)
}

/// Plan a selective update from a torrent (magnet or `.torrent` bytes). Only
/// the tail/central-directory pieces are fetched; no content pieces.
pub fn plan_from_torrent(
    spec: TorrentSourceSpec,
    config: TorrentConfig,
    game_dir: &Path,
    options: &SelectiveOptions,
    progress: &Progress,
) -> Result<PlanResult, UpdateError> {
    let reader = open_reader(spec, config)?;
    plan_from_open_torrent(reader, game_dir, options, progress)
}

pub(super) fn transfer_stats(
    reader: &mut TorrentReader,
    archive_size: u64,
    piece_length: u64,
    pieces_total: usize,
) -> TorrentTransfer {
    let pieces_requested = reader.pieces_requested();
    let requested_piece_bytes = reader.requested_bytes();
    let st = reader.status();
    TorrentTransfer {
        archive_size,
        piece_length,
        pieces_total,
        pieces_requested,
        requested_piece_bytes,
        payload_downloaded: st.total_payload_download,
        payload_uploaded: st.total_payload_upload,
    }
}

/// Plan from an already-open torrent reader for a ZIP archive, fetching only
/// the tail/central-directory pieces.
pub fn plan_from_open_torrent(
    mut reader: TorrentReader,
    game_dir: &Path,
    options: &SelectiveOptions,
    progress: &Progress,
) -> Result<PlanResult, UpdateError> {
    let piece_length = reader.piece_length;
    let total_pieces = reader.num_pieces;
    let archive_len = reader.total_size;
    progress.emit(&UpdateEvent::TorrentMetadata {
        archive_size: archive_len,
        piece_length,
        pieces_total: total_pieces,
    });
    let save_dir = reader.save_dir.clone();
    let result = prepare(
        &mut reader,
        archive_len,
        game_dir,
        options,
        Some(&save_dir),
        progress,
    );
    // Planning is read-only for the target and leaves any resume data in place.
    let transfer = transfer_stats(&mut reader, archive_len, piece_length, total_pieces);
    let (_archive, _manifest, plan) = result?;
    Ok(PlanResult {
        plan,
        torrent: Some(transfer),
    })
}

/// Run the selective update from a torrent (`.torrent` bytes or magnet URI).
pub fn selective_update_from_torrent(
    spec: TorrentSourceSpec,
    config: TorrentConfig,
    game_dir: &Path,
    options: &SelectiveOptions,
    progress: &Progress,
) -> Result<UpdateReport, UpdateError> {
    let cancel = config.cancel.clone();
    let mut reader = open_reader(spec, config)?;
    let resume = resume_location(&reader);
    let piece_length = reader.piece_length;
    let total_pieces = reader.num_pieces;
    let archive_len = reader.total_size;
    progress.emit(&UpdateEvent::TorrentMetadata {
        archive_size: archive_len,
        piece_length,
        pieces_total: total_pieces,
    });
    let save_dir = reader.save_dir.clone();
    let result = selective_update_from_reader_with_work(
        &mut reader,
        archive_len,
        game_dir,
        options,
        Some(&save_dir),
        cancel.as_deref(),
        progress,
    );
    let transfer = transfer_stats(&mut reader, archive_len, piece_length, total_pieces);
    let mut report = result?;
    report.torrent = Some(transfer);
    drop(reader);
    discard_resume(resume)?;
    Ok(report)
}
