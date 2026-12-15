//! Step 4: Selective update orchestration.
//!
//! Pipeline: parse only the ZIP tail / central directory (fetching just the
//! pieces that hold them, when the source is a torrent), diff against the local
//! game folder, then download/extract only the changed entries. Every file is
//! streamed through a temporary file, CRC32-verified, and atomically renamed
//! into place. Orphaned files are deleted only after all writes succeeded.

use crate::diff::{self, ChangeReason, DiffManifest, DiffOptions};
use crate::torrent::{
    TorrentConfig, TorrentError, TorrentReader, TorrentSourceSpec,
};
use crate::ziparch::{self, ZipArchive, ZipEntry, ZipError};
use crate::reinstall::{self, ArchiveFormat, ReinstallOptions, ReinstallReport};
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

#[derive(Debug, thiserror::Error)]
pub enum UpdateError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("ZIP error: {0}")]
    Zip(#[from] ZipError),
    #[error("diff error: {0}")]
    Diff(#[from] diff::DiffError),
    #[error("torrent error: {0}")]
    Torrent(#[from] TorrentError),
    #[error("failed to update '{path}': {message}")]
    FileFailed { path: PathBuf, message: String },
    #[error("unsupported archive: {0}")]
    UnsupportedArchive(String),
    #[error("reinstall error: {0}")]
    Reinstall(#[from] crate::reinstall::ReinstallError),
}

/// One planned change, suitable for displaying to a user (CLI/TUI/GUI).
#[derive(Debug, Clone)]
pub struct PlannedChange {
    /// Path relative to the game root.
    pub path: PathBuf,
    /// Path inside the archive.
    pub archive_name: String,
    pub reason: ChangeReason,
    pub compressed_size: u64,
    pub uncompressed_size: u64,
    pub crc32: u32,
}

#[derive(Debug, Clone)]
pub struct PlanSummary {
    pub archive_size: u64,
    pub total_archive_entries: usize,
    pub changed: Vec<PlannedChange>,
    pub unchanged_count: usize,
    pub skipped_count: usize,
    pub delete_files: Vec<PathBuf>,
    /// Sum of compressed sizes of changed entries (bytes to decompress/extract).
    pub changed_compressed_bytes: u64,
    /// Sum of uncompressed sizes of changed entries.
    pub changed_uncompressed_bytes: u64,
    /// Disk space needed on the game filesystem to perform this plan.
    pub required_disk_bytes: u64,
    /// Free bytes on the filesystem containing the game directory.
    pub free_disk_bytes: Option<u64>,
    /// Total size of the filesystem containing the game directory.
    pub disk_total_bytes: Option<u64>,
}

impl PlanSummary {
    pub fn new_files(&self) -> usize {
        self.changed
            .iter()
            .filter(|c| c.reason == ChangeReason::Missing)
            .count()
    }

    pub fn modified_files(&self) -> usize {
        self.changed.len() - self.new_files()
    }
}

#[derive(Debug, Clone, Default)]
pub struct TorrentTransfer {
    pub archive_size: u64,
    pub piece_length: u64,
    pub pieces_total: usize,
    pub pieces_requested: usize,
    pub requested_piece_bytes: u64,
    pub payload_downloaded: i64,
    pub payload_uploaded: i64,
}

#[derive(Debug, Clone)]
pub struct UpdateReport {
    pub plan: PlanSummary,
    pub files_written: usize,
    pub files_deleted: usize,
    pub bytes_written: u64,
    pub torrent: Option<TorrentTransfer>,
}

#[derive(Debug, Clone)]
pub enum UpdateEvent {
    ParsingArchive,
    TorrentMetadata {
        archive_size: u64,
        piece_length: u64,
        pieces_total: usize,
    },
    Plan(PlanSummary),
    FileStarted {
        index: usize,
        total: usize,
        path: PathBuf,
        compressed_size: u64,
        uncompressed_size: u64,
    },
    FileFinished {
        index: usize,
        total: usize,
        path: PathBuf,
        uncompressed_size: u64,
    },
    FileDeleted {
        path: PathBuf,
    },
    /// A non-ZIP torrent is being fully downloaded because selective extraction
    /// is impossible (7z/RAR).
    ReinstallDownload {
        archive_size: u64,
        format: String,
    },
    /// A full reinstall was planned (old folder removed, archive unpacked fresh).
    ReinstallPlanned {
        plan: PlanSummary,
        format: String,
        reason: String,
    },
    ExtractStarted {
        total_entries: usize,
        total_bytes: u64,
    },
    ReinstallComplete {
        extracted_entries: usize,
        total_bytes: u64,
    },
    Complete(UpdateReport),
}

/// Thread-safe progress callback: events can be forwarded to a CLI printer, a
/// TUI/GUI channel, a test collector, etc. `core` stays UI-agnostic.
#[derive(Clone)]
pub struct Progress(Arc<Mutex<dyn FnMut(&UpdateEvent) + Send>>);

impl Progress {
    pub fn new<F: FnMut(&UpdateEvent) + Send + 'static>(f: F) -> Self {
        Self(Arc::new(Mutex::new(f)))
    }

    pub fn silent() -> Self {
        Self::new(|_| {})
    }

    pub fn emit(&self, event: &UpdateEvent) {
        if let Ok(mut guard) = self.0.lock() {
            (guard)(event);
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct SelectiveOptions {
    /// Only consider archive entries under this prefix (e.g. `"Game/"`) and
    /// strip it when mapping to local paths.
    pub include_prefix: Option<String>,
    /// Delete local files that are not present in the archive.
    pub delete_orphans: bool,
}

#[derive(Debug, Clone)]
pub struct PlanResult {
    pub plan: PlanSummary,
    pub torrent: Option<TorrentTransfer>,
}

fn into_slice(manifest: &DiffManifest) -> Vec<PlannedChange> {
    manifest
        .changed
        .iter()
        .map(|c| PlannedChange {
            path: c.local_path.clone(),
            archive_name: c.entry.filename.clone(),
            reason: c.reason,
            compressed_size: c.entry.compressed_size,
            uncompressed_size: c.entry.uncompressed_size,
            crc32: c.entry.crc32,
        })
        .collect()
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
    PlanSummary {
        archive_size: archive_len,
        total_archive_entries,
        changed,
        unchanged_count: manifest.unchanged_count,
        skipped_count: manifest.skipped_count,
        delete_files: manifest.delete_list.files.clone(),
        changed_compressed_bytes,
        changed_uncompressed_bytes,
        required_disk_bytes: changed_uncompressed_bytes,
        free_disk_bytes: None,
        disk_total_bytes: None,
    }
}

fn diff_options(options: &SelectiveOptions) -> DiffOptions {
    DiffOptions {
        include_prefix: options.include_prefix.clone(),
        compute_delete_list: options.delete_orphans,
    }
}

/// Parse the tail/central directory and diff, without modifying the game dir.
fn prepare<R: Read + Seek>(
    reader: &mut R,
    archive_len: u64,
    game_dir: &Path,
    options: &SelectiveOptions,
    progress: &Progress,
) -> Result<(ZipArchive, DiffManifest, PlanSummary), UpdateError> {
    progress.emit(&UpdateEvent::ParsingArchive);
    let archive = ZipArchive::parse_tail(reader, archive_len)?;
    let manifest = diff::diff_archive(&archive.entries, game_dir, &diff_options(options))?;
    let mut plan = plan_from_manifest(archive_len, archive.entries.len(), &manifest);
    if let Some(space) = crate::disk::disk_space_for_path(game_dir) {
        plan.free_disk_bytes = Some(space.available);
        plan.disk_total_bytes = Some(space.total);
    }
    progress.emit(&UpdateEvent::Plan(plan.clone()));
    Ok((archive, manifest, plan))
}

/// Selective update from any random-access source of the archive bytes.
/// Reads trigger whatever transfers are needed; the game folder is only
/// modified after the plan is computed, file by file (atomically).
pub fn selective_update_from_reader<R: Read + Seek>(
    reader: &mut R,
    archive_len: u64,
    game_dir: &Path,
    options: &SelectiveOptions,
    progress: &Progress,
) -> Result<UpdateReport, UpdateError> {
    let (_archive, manifest, plan) = prepare(reader, archive_len, game_dir, options, progress)?;
    let total = manifest.changed.len();
    let mut files_written = 0usize;
    let mut bytes_written = 0u64;

    for (index, change) in manifest.changed.iter().enumerate() {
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

    // Orphaned files are deleted only after every archive entry was written.
    let mut files_deleted = 0usize;
    for rel in &manifest.delete_list.files {
        let path = game_dir.join(rel);
        match fs::symlink_metadata(&path) {
            Ok(meta) if meta.is_file() || meta.file_type().is_symlink() => {
                fs::remove_file(&path)?;
                files_deleted += 1;
                progress.emit(&UpdateEvent::FileDeleted { path: rel.clone() });
                prune_empty_dirs(game_dir, path.parent());
            }
            _ => {}
        }
    }

    let report = UpdateReport {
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
    let (_archive, _manifest, plan) = prepare(&mut file, len, game_dir, options, progress)?;
    Ok(PlanResult { plan, torrent: None })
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
    let reader = TorrentReader::open(spec, config)?;
    plan_from_open_torrent(reader, game_dir, options, progress)
}

fn transfer_stats(
    reader: &mut TorrentReader,
    archive_size: u64,
    piece_length: u64,
    pieces_total: usize,
) -> TorrentTransfer {
    let pieces_requested = reader.pieces_requested;
    let requested_piece_bytes = reader.requested_bytes;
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
    let result = prepare(&mut reader, archive_len, game_dir, options, progress);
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
    let mut reader = TorrentReader::open(spec, config)?;
    let piece_length = reader.piece_length;
    let total_pieces = reader.num_pieces;
    let archive_len = reader.total_size;
    progress.emit(&UpdateEvent::TorrentMetadata {
        archive_size: archive_len,
        piece_length,
        pieces_total: total_pieces,
    });
    let result = selective_update_from_reader(&mut reader, archive_len, game_dir, options, progress);
    let transfer = transfer_stats(&mut reader, archive_len, piece_length, total_pieces);
    let mut report = result?;
    report.torrent = Some(transfer);
    Ok(report)
}

/// Write one entry to `target` via a temporary sibling file: stream-decompress,
/// verify size + CRC32, flush, then rename atomically. On any failure the temp
/// file is removed and an existing `target` is left untouched.
pub fn write_entry_atomic<R: Read + Seek>(
    reader: &mut R,
    entry: &ZipEntry,
    target: &Path,
    display_path: &Path,
) -> Result<u64, UpdateError> {
    let parent = target.parent().unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent)?;
    let file_name = target
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "entry".into());
    let tmp = parent.join(format!(".{file_name}.gameup.tmp"));
    let _ = fs::remove_file(&tmp);

    let result = (|| -> Result<u64, ZipError> {
        let mut f = File::create(&tmp)?;
        let (written, _crc) = ziparch::extract_entry_to(reader, entry, &mut f)?;
        f.flush()?;
        f.sync_all()?;
        Ok(written)
    })();

    match result {
        Ok(written) => {
            if let Err(e) = fs::rename(&tmp, target) {
                let _ = fs::remove_file(&tmp);
                return Err(UpdateError::FileFailed {
                    path: display_path.to_path_buf(),
                    message: format!("rename failed: {e}"),
                });
            }
            Ok(written)
        }
        Err(e) => {
            let _ = fs::remove_file(&tmp);
            Err(UpdateError::FileFailed {
                path: display_path.to_path_buf(),
                message: e.to_string(),
            })
        }
    }
}

fn prune_empty_dirs(game_dir: &Path, mut dir: Option<&Path>) {
    while let Some(d) = dir {
        if d == game_dir || !d.starts_with(game_dir) {
            break;
        }
        match fs::read_dir(d) {
            Ok(mut entries) => {
                if entries.next().is_some() {
                    break;
                }
            }
            Err(_) => break,
        }
        if fs::remove_dir(d).is_err() {
            break;
        }
        dir = d.parent();
    }
}

/// Result of [`update_from_torrent_auto`].
#[derive(Debug)]
pub enum UpdateOutcome {
    Selective(UpdateReport),
    Reinstall(ReinstallReport),
}

/// Update from a torrent, choosing the strategy from the archive's filename
/// extension (falling back to leading magic bytes only for unknown names):
/// ZIP archives get the selective piece-level update; 7z/RAR archives and
/// `force_reinstall` are fully downloaded (all pieces) and then cleanly
/// reinstalled because they cannot be selectively extracted.
pub fn update_from_torrent_auto(
    spec: TorrentSourceSpec,
    config: TorrentConfig,
    game_dir: &Path,
    options: &SelectiveOptions,
    reinstall_options: &ReinstallOptions,
    force_reinstall: bool,
    progress: &Progress,
) -> Result<UpdateOutcome, UpdateError> {
    let save_dir = config.save_dir.clone();
    let mut reader = TorrentReader::open(spec, config)?;
    let piece_length = reader.piece_length;
    let total_pieces = reader.num_pieces;
    let archive_len = reader.total_size;
    progress.emit(&UpdateEvent::TorrentMetadata {
        archive_size: archive_len,
        piece_length,
        pieces_total: total_pieces,
    });

    // Prefer the torrent's file name so a normal `.zip` torrent does not have
    // to fetch piece 0 just to probe the archive format.
    let format = match reinstall::format_from_name(&reader.file_name) {
        Some(f) => f,
        None => {
            let mut magic = [0u8; 6];
            let n = reader.read(&mut magic)?;
            reader.seek(SeekFrom::Start(0))?;
            reinstall::detect_format_magic(&magic[..n]).ok_or_else(|| {
                UpdateError::UnsupportedArchive(
                    "the torrent's file is not a recognized archive (expected ZIP, 7z or RAR)".into(),
                )
            })?
        }
    };

    if format == ArchiveFormat::Zip && !force_reinstall {
        let result = selective_update_from_reader(&mut reader, archive_len, game_dir, options, progress);
        let transfer = transfer_stats(&mut reader, archive_len, piece_length, total_pieces);
        let mut report = result?;
        report.torrent = Some(transfer);
        return Ok(UpdateOutcome::Selective(report));
    }

    // --- Non-ZIP: download everything, then clean reinstall ----------------
    progress.emit(&UpdateEvent::ReinstallDownload {
        archive_size: archive_len,
        format: format.label().to_string(),
    });
    let full_path = save_dir.join(format!("{}.full-{}", reader.file_name, std::process::id()));
    {
        let mut out = File::create(&full_path)?;
        let mut buf = vec![0u8; 1024 * 1024];
        loop {
            let n = reader.read(&mut buf)?;
            if n == 0 {
                break;
            }
            out.write_all(&buf[..n])?;
        }
        out.flush()?;
        out.sync_all()?;
    }
    drop(reader);
    let reinstall_result = reinstall::reinstall_archive(&full_path, game_dir, reinstall_options, progress);
    let _ = fs::remove_file(&full_path);
    Ok(UpdateOutcome::Reinstall(reinstall_result?))
}
