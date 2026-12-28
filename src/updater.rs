//! Step 4: Selective update orchestration.
//!
//! Pipeline: parse only the ZIP tail / central directory (fetching just the
//! pieces that hold them, when the source is a torrent), diff against the local
//! game folder, then download/extract only the changed entries. Every file is
//! streamed through a temporary file, CRC32-verified, and atomically renamed
//! into place. Orphaned files are deleted only after all writes succeeded.

use crate::diff::{
    self, ChangeReason, DeletionNotConfirmed, DeletionOptions, DiffManifest, DiffOptions,
};
use crate::disk::{self, DiskAccounting, DiskBudgetError, DiskBudgetOptions, SpaceOp};
use crate::filter::FilterOptions;
use crate::history::{self, HistoryOptions};
use crate::manifest::ManifestError;
use crate::reinstall::{self, ArchiveFormat, ReinstallOptions, ReinstallReport};
use crate::torrent::{TorrentConfig, TorrentError, TorrentReader, TorrentSourceSpec};
use crate::ziparch::{self, ZipArchive, ZipEntry, ZipError};
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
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
    #[error("update interrupted")]
    Interrupted,
    #[error("resume error: {0}")]
    Resume(#[from] crate::resume::ResumeError),
    #[error("reinstall error: {0}")]
    Reinstall(#[from] crate::reinstall::ReinstallError),
    #[error(transparent)]
    DiskBudget(#[from] DiskBudgetError),
    #[error(transparent)]
    DeletionNotConfirmed(#[from] DeletionNotConfirmed),
    #[error(transparent)]
    Manifest(#[from] ManifestError),
    #[error(transparent)]
    History(#[from] history::HistoryError),
    #[error("unsafe path in deletion list: '{0}'")]
    UnsafeDeletePath(PathBuf),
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
    pub old_size: u64,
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
    /// Local files absent from the archive that the user chose to keep.
    pub kept_files: Vec<PathBuf>,
    /// Automatically detected single archive root; `None` for explicit prefixes,
    /// root-level layouts, and multi-root archives.
    pub detected_prefix: Option<String>,
    /// Sum of compressed sizes of changed entries (bytes to decompress/extract).
    pub changed_compressed_bytes: u64,
    /// Sum of uncompressed sizes of changed entries.
    pub changed_uncompressed_bytes: u64,
    /// Disk space needed on the game filesystem to perform this plan.
    pub required_disk_bytes: u64,
    /// Net permanent and temporary peak disk usage for this plan.
    pub disk_accounting: DiskAccounting,
    /// Work/cache bytes on the target filesystem during the update.
    pub work_disk_bytes: u64,
    /// Whether optional rollback history is enabled for this plan.
    pub history_enabled: bool,
    /// Bytes enabling rollback history would store (exposed before use).
    pub history_bytes: u64,
    /// Free bytes on the filesystem containing the game directory.
    pub free_disk_bytes: Option<u64>,
    /// Total size of the filesystem containing the game directory.
    pub disk_total_bytes: Option<u64>,
    /// Effective opt-in include/exclude filters (empty when disabled).
    pub filters: FilterOptions,
    /// SHA-256 fingerprint of the local archive file, when computed.
    pub archive_sha256: Option<String>,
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
    pub files_kept: Vec<PathBuf>,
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
    /// Emitted before modifying the target directory when local files are
    /// absent from the new archive and scheduled for deletion.
    DeletionWarning {
        files: Vec<PathBuf>,
    },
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
    FileKept {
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
type ProgressCallback = dyn FnMut(&UpdateEvent) + Send;

#[derive(Clone)]
pub struct Progress(Arc<Mutex<ProgressCallback>>);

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

#[derive(Debug, Clone)]
pub struct SelectiveOptions {
    /// Only consider archive entries under this prefix (e.g. `"Game/"`) and
    /// strip it when mapping to local paths.
    pub include_prefix: Option<String>,
    /// Detect and delete local files that are not present in the archive
    /// (enabled by default).
    pub delete_orphans: bool,
    /// Deletion confirmation and keep-selection options.
    pub deletion: DeletionOptions,
    /// Optional opt-in manifest mode: record GameUP-installed files in
    /// `.gameup-manifest` (off by default).
    pub use_manifest: bool,
    /// Optional opt-in rollback history: keep replaced/deleted files for
    /// `gameup rollback` (off by default).
    pub history: HistoryOptions,
    /// Disk-space budget and low-space mode options.
    pub disk: DiskBudgetOptions,
    /// Optional opt-in include/exclude filters (off by default).
    pub filters: FilterOptions,
}

impl Default for SelectiveOptions {
    fn default() -> Self {
        Self {
            include_prefix: None,
            delete_orphans: true,
            deletion: DeletionOptions::default(),
            use_manifest: false,
            history: HistoryOptions::default(),
            disk: DiskBudgetOptions::default(),
            filters: FilterOptions::default(),
        }
    }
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
            old_size: c.old_size(),
            crc32: c.entry.crc32,
        })
        .collect()
}

fn space_ops_from_manifest(manifest: &DiffManifest, changed: &[PlannedChange]) -> Vec<SpaceOp> {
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

fn diff_options(options: &SelectiveOptions) -> DiffOptions {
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
fn prepare<R: Read + Seek>(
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

fn delete_orphans(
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

fn cancelled(cancel: Option<&AtomicBool>) -> bool {
    cancel.is_some_and(|flag| flag.load(Ordering::Relaxed))
}

fn reader_io_error(cancel: Option<&AtomicBool>, err: std::io::Error) -> UpdateError {
    if cancelled(cancel) {
        UpdateError::Interrupted
    } else {
        UpdateError::Io(err)
    }
}

fn open_reader(
    spec: TorrentSourceSpec,
    config: TorrentConfig,
) -> Result<TorrentReader, UpdateError> {
    TorrentReader::open(spec, config).map_err(|err| match err {
        TorrentError::Interrupted => UpdateError::Interrupted,
        other => UpdateError::Torrent(other),
    })
}

fn resume_location(reader: &TorrentReader) -> Option<(std::path::PathBuf, String)> {
    reader
        .resume_location()
        .map(|(root, key)| (root.to_path_buf(), key.to_string()))
}

fn discard_resume(location: Option<(std::path::PathBuf, String)>) -> Result<(), UpdateError> {
    if let Some((root, key)) = location {
        crate::resume::discard(&root, &key)?;
    }
    Ok(())
}

fn selective_update_from_reader_with_work<R: Read + Seek>(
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

fn selective_update_inner<R: Read + Seek>(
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

fn transfer_stats(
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

/// Create a new sibling temporary file without clobbering an existing path
/// (for example a user-kept file that happens to have the temp name). The
/// standard `.<name>.gameup.tmp` name is used when free; otherwise a unique
/// fallback with the same suffix is created.
pub(crate) fn create_sibling_temp(
    parent: &Path,
    file_name: &str,
) -> std::io::Result<(PathBuf, File)> {
    let standard = parent.join(format!(".{file_name}.gameup.tmp"));
    match OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&standard)
    {
        Ok(file) => return Ok((standard, file)),
        Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => {}
        Err(err) => return Err(err),
    }
    static NEXT_TEMP: AtomicU64 = AtomicU64::new(0);
    for _ in 0..1024 {
        let id = NEXT_TEMP.fetch_add(1, Ordering::Relaxed);
        let tmp = parent.join(format!(
            ".{file_name}.{}.{id}.gameup.tmp",
            std::process::id()
        ));
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp)
        {
            Ok(file) => return Ok((tmp, file)),
            Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(err) => return Err(err),
        }
    }
    Err(std::io::Error::new(
        std::io::ErrorKind::AlreadyExists,
        "could not create a unique temporary sibling file",
    ))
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
    let (tmp, mut f) = create_sibling_temp(parent, &file_name).map_err(|err| {
        UpdateError::FileFailed {
            path: display_path.to_path_buf(),
            message: err.to_string(),
        }
    })?;

    let result = (|| -> Result<u64, ZipError> {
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

pub(crate) fn prune_empty_dirs(game_dir: &Path, mut dir: Option<&Path>) {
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
    let cancel = config.cancel.clone();
    let mut reader = open_reader(spec, config)?;
    let storage_dir = reader.save_dir.clone();
    let resume = resume_location(&reader);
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
            let n = reader
                .read(&mut magic)
                .map_err(|err| reader_io_error(cancel.as_deref(), err))?;
            reader.seek(SeekFrom::Start(0))?;
            reinstall::detect_format_magic(&magic[..n]).ok_or_else(|| {
                UpdateError::UnsupportedArchive(
                    "the torrent's file is not a recognized archive (expected ZIP, 7z or RAR)"
                        .into(),
                )
            })?
        }
    };

    if format == ArchiveFormat::Zip && !force_reinstall {
        let result = selective_update_from_reader_with_work(
            &mut reader,
            archive_len,
            game_dir,
            options,
            Some(&storage_dir),
            cancel.as_deref(),
            progress,
        );
        let transfer = transfer_stats(&mut reader, archive_len, piece_length, total_pieces);
        let mut report = result?;
        report.torrent = Some(transfer);
        drop(reader);
        discard_resume(resume)?;
        return Ok(UpdateOutcome::Selective(report));
    }

    // --- Non-ZIP: download everything, then clean reinstall ----------------
    progress.emit(&UpdateEvent::ReinstallDownload {
        archive_size: archive_len,
        format: format.label().to_string(),
    });
    let full_path = save_dir.join(format!("{}.full-{}", reader.file_name, std::process::id()));
    let download = (|| -> Result<(), UpdateError> {
        let mut out = File::create(&full_path)?;
        let mut buf = vec![0u8; 1024 * 1024];
        loop {
            let n = reader
                .read(&mut buf)
                .map_err(|err| reader_io_error(cancel.as_deref(), err))?;
            if n == 0 {
                break;
            }
            out.write_all(&buf[..n])?;
        }
        out.flush()?;
        out.sync_all()?;
        Ok(())
    })();
    if let Err(err) = download {
        let _ = fs::remove_file(&full_path);
        return Err(err);
    }
    drop(reader);
    let reinstall_result =
        reinstall::reinstall_archive(&full_path, game_dir, reinstall_options, progress);
    let _ = fs::remove_file(&full_path);
    let report = reinstall_result?;
    discard_resume(resume)?;
    Ok(UpdateOutcome::Reinstall(report))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::disk::DiskBudgetError;
    use std::io::Write;
    use zip::CompressionMethod;
    use zip::write::SimpleFileOptions;

    fn make_zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut buf = std::io::Cursor::new(Vec::new());
        {
            let mut w = zip::ZipWriter::new(&mut buf);
            let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
            for (name, data) in entries {
                w.start_file(*name, opts).unwrap();
                w.write_all(data).unwrap();
            }
            w.finish().unwrap();
        }
        buf.into_inner()
    }

    fn temp_dir(label: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "gameup-updater-test-{}-{}",
            std::process::id(),
            label
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn plan_event_carries_exact_payload_for_missing_modified_and_unchanged_entries() {
        let dir = temp_dir("event-payload");
        fs::write(dir.join("modified.txt"), b"old").unwrap();

        let archive = make_zip(&[
            ("modified.txt", b"new-value"),
            ("new.txt", b"brand-new"),
            ("unchanged.txt", b"same"),
        ]);
        fs::write(dir.join("unchanged.txt"), b"same").unwrap();

        let events = Arc::new(Mutex::new(Vec::new()));
        let events_ref = Arc::clone(&events);
        let progress = Progress::new(move |event| {
            events_ref.lock().unwrap().push(event.clone());
        });
        let mut cursor = std::io::Cursor::new(&archive);

        let (_, _, plan) = prepare(
            &mut cursor,
            archive.len() as u64,
            &dir,
            &SelectiveOptions::default(),
            None,
            &progress,
        )
        .unwrap();

        let payloads: Vec<_> = events
            .lock()
            .unwrap()
            .iter()
            .filter_map(|event| match event {
                UpdateEvent::Plan(payload) => Some(payload.clone()),
                _ => None,
            })
            .collect();
        assert_eq!(payloads.len(), 1);
        assert_eq!(payloads[0].changed.len(), 2);
        assert_eq!(payloads[0].unchanged_count, 1);
        let modified = payloads[0]
            .changed
            .iter()
            .find(|change| change.path == *"modified.txt")
            .unwrap();
        assert_eq!(
            modified.reason,
            ChangeReason::SizeMismatch { local_size: 3 }
        );
        assert_eq!(modified.old_size, 3);
        assert_eq!(modified.uncompressed_size, 9);
        let new = payloads[0]
            .changed
            .iter()
            .find(|change| change.path == *"new.txt")
            .unwrap();
        assert_eq!(new.reason, ChangeReason::Missing);
        assert_eq!(new.old_size, 0);
        assert_eq!(new.uncompressed_size, 9);
        assert_eq!(
            payloads[0].changed_compressed_bytes,
            plan.changed_compressed_bytes
        );

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn replacement_plan_reports_small_net_change_and_largest_temp_peak() {
        let dir = temp_dir("replace-plan");
        let old_big = vec![b'A'; 10 * 1024];
        let new_big = vec![b'B'; 11 * 1024];
        let small = vec![b'C'; 1024];
        fs::write(dir.join("big.bin"), &old_big).unwrap();
        fs::write(dir.join("keep.bin"), b"unchanged").unwrap();

        let archive = make_zip(&[
            ("big.bin", &new_big),
            ("keep.bin", b"unchanged"),
            ("small.bin", &small),
        ]);
        let mut cursor = std::io::Cursor::new(&archive);
        let (_, _, plan) = prepare(
            &mut cursor,
            archive.len() as u64,
            &dir,
            &SelectiveOptions::default(),
            None,
            &Progress::silent(),
        )
        .unwrap();

        // Net change is +1 KiB (big.bin) + 1 KiB (small.bin) = +2 KiB.
        assert_eq!(plan.disk_accounting.net_change_bytes, 2048);
        // Temporary peak is 11 KiB (writing big.bin temp before old big.bin is replaced).
        assert_eq!(plan.disk_accounting.temporary_peak_bytes, 11 * 1024);
        assert_eq!(plan.required_disk_bytes, 11 * 1024);
        // Total changed uncompressed bytes is 12 KiB, distinct from net change.
        assert_eq!(plan.changed_uncompressed_bytes, 12 * 1024);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn default_mode_blocks_when_free_space_below_temporary_peak() {
        let dir = temp_dir("block-peak");
        let old_big = vec![b'A'; 10 * 1024];
        let new_big = vec![b'B'; 11 * 1024];
        fs::write(dir.join("big.bin"), &old_big).unwrap();

        let archive = make_zip(&[("big.bin", &new_big)]);
        let mut cursor = std::io::Cursor::new(&archive);
        let opts = SelectiveOptions {
            disk: DiskBudgetOptions {
                available_space_override: Some(4 * 1024),
                ..Default::default()
            },
            ..Default::default()
        };
        let err = selective_update_from_reader(
            &mut cursor,
            archive.len() as u64,
            &dir,
            &opts,
            &Progress::silent(),
        )
        .unwrap_err();
        assert!(matches!(
            err,
            UpdateError::DiskBudget(DiskBudgetError::Insufficient {
                needed,
                available: 4096
            }) if needed == 11 * 1024
        ));
        // Existing file must remain untouched.
        assert_eq!(fs::read(dir.join("big.bin")).unwrap(), old_big);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn low_space_mode_requires_risk_confirmation_and_updates_when_confirmed() {
        let dir = temp_dir("low-space");
        let old_big = vec![b'A'; 10 * 1024];
        let new_big = vec![b'B'; 11 * 1024];
        fs::write(dir.join("big.bin"), &old_big).unwrap();
        fs::write(dir.join("orphan.bin"), b"orphan-data").unwrap();

        let archive = make_zip(&[("big.bin", &new_big)]);
        let mut cursor = std::io::Cursor::new(&archive);

        // Unconfirmed low-space mode must fail before touching disk.
        let mut unconfirmed = SelectiveOptions {
            delete_orphans: true,
            disk: DiskBudgetOptions {
                low_space_mode: true,
                confirm_low_space_risk: false,
                available_space_override: Some(2 * 1024),
            },
            ..Default::default()
        };
        unconfirmed.deletion.confirm_delete = true;
        let err = selective_update_from_reader(
            &mut cursor,
            archive.len() as u64,
            &dir,
            &unconfirmed,
            &Progress::silent(),
        )
        .unwrap_err();
        assert!(matches!(
            err,
            UpdateError::DiskBudget(DiskBudgetError::LowSpaceRiskNotConfirmed)
        ));
        assert_eq!(fs::read(dir.join("big.bin")).unwrap(), old_big);
        assert!(dir.join("orphan.bin").exists());

        // Confirmed low-space mode needs only low_space_peak_bytes (1024 - 11 = 1013 bytes).
        cursor.set_position(0);
        let mut confirmed = SelectiveOptions {
            delete_orphans: true,
            disk: DiskBudgetOptions {
                low_space_mode: true,
                confirm_low_space_risk: true,
                available_space_override: Some(2 * 1024),
            },
            ..Default::default()
        };
        confirmed.deletion.confirm_delete = true;
        let report = selective_update_from_reader(
            &mut cursor,
            archive.len() as u64,
            &dir,
            &confirmed,
            &Progress::silent(),
        )
        .unwrap();
        assert_eq!(report.files_written, 1);
        assert_eq!(report.files_deleted, 1);
        assert_eq!(fs::read(dir.join("big.bin")).unwrap(), new_big);
        assert!(!dir.join("orphan.bin").exists());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn default_plan_detects_missing_local_files_and_emits_deletion_warning() {
        let dir = temp_dir("default-delete-warn");
        fs::write(dir.join("a.txt"), b"v1").unwrap();
        fs::write(dir.join("extra.txt"), b"extra").unwrap();
        fs::create_dir_all(dir.join("sub")).unwrap();
        fs::write(dir.join("sub/old.txt"), b"old").unwrap();

        let archive = make_zip(&[("a.txt", b"v2")]);
        let mut cursor = std::io::Cursor::new(&archive);
        let events = Arc::new(Mutex::new(Vec::new()));
        let events_ref = Arc::clone(&events);
        let progress = Progress::new(move |ev| {
            events_ref.lock().unwrap().push(ev.clone());
        });

        let (_, _, plan) = prepare(
            &mut cursor,
            archive.len() as u64,
            &dir,
            &SelectiveOptions::default(),
            None,
            &progress,
        )
        .unwrap();

        assert_eq!(
            plan.delete_files,
            vec![PathBuf::from("extra.txt"), PathBuf::from("sub/old.txt")]
        );
        let events = events.lock().unwrap();
        assert!(events.iter().any(|e| matches!(
            e,
            UpdateEvent::DeletionWarning { files }
                if files == &vec![PathBuf::from("extra.txt"), PathBuf::from("sub/old.txt")]
        )));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn update_requires_confirmation_when_deletions_present_and_preserves_kept_files() {
        let dir = temp_dir("keep-and-confirm");
        fs::write(dir.join("a.txt"), b"v1").unwrap();
        fs::write(dir.join("delete_me.txt"), b"bye").unwrap();
        fs::write(dir.join("keep_me.txt"), b"stay").unwrap();

        let archive = make_zip(&[("a.txt", b"v2")]);
        let mut cursor = std::io::Cursor::new(&archive);

        // Unconfirmed update must fail before modifying target directory.
        let err = selective_update_from_reader(
            &mut cursor,
            archive.len() as u64,
            &dir,
            &SelectiveOptions::default(),
            &Progress::silent(),
        )
        .unwrap_err();
        assert!(matches!(err, UpdateError::DeletionNotConfirmed(_)));
        assert_eq!(fs::read(dir.join("a.txt")).unwrap(), b"v1");
        assert!(dir.join("delete_me.txt").exists());
        assert!(dir.join("keep_me.txt").exists());

        // Keeping one file and confirming deletes only the non-kept file.
        cursor.set_position(0);
        let events = Arc::new(Mutex::new(Vec::new()));
        let events_ref = Arc::clone(&events);
        let progress = Progress::new(move |ev| {
            events_ref.lock().unwrap().push(ev.clone());
        });
        let mut opts = SelectiveOptions::default();
        opts.deletion
            .keep_files
            .insert(PathBuf::from("keep_me.txt"));
        opts.deletion.confirm_delete = true;

        let report =
            selective_update_from_reader(&mut cursor, archive.len() as u64, &dir, &opts, &progress)
                .unwrap();

        assert_eq!(
            report.plan.delete_files,
            vec![PathBuf::from("delete_me.txt")]
        );
        assert_eq!(report.plan.kept_files, vec![PathBuf::from("keep_me.txt")]);
        assert_eq!(report.files_deleted, 1);
        assert_eq!(report.files_kept, vec![PathBuf::from("keep_me.txt")]);
        assert!(!dir.join("delete_me.txt").exists());
        assert_eq!(fs::read(dir.join("keep_me.txt")).unwrap(), b"stay");
        assert_eq!(fs::read(dir.join("a.txt")).unwrap(), b"v2");

        let events = events.lock().unwrap();
        assert!(events.iter().any(|e| matches!(
            e,
            UpdateEvent::DeletionWarning { files } if files == &vec![PathBuf::from("delete_me.txt")]
        )));
        assert!(events.iter().any(|e| matches!(
            e,
            UpdateEvent::FileKept { path } if path == &PathBuf::from("keep_me.txt")
        )));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn delete_orphans_rejects_path_traversal() {
        let parent = temp_dir("delete-traversal");
        let game_dir = parent.join("game");
        fs::create_dir_all(&game_dir).unwrap();
        let outside = parent.join("outside.txt");
        fs::write(&outside, b"must-not-delete").unwrap();

        let err = delete_orphans(
            &game_dir,
            &[PathBuf::from("../outside.txt")],
            &Progress::silent(),
        )
        .unwrap_err();
        assert!(matches!(err, UpdateError::UnsafeDeletePath(_)));
        assert!(outside.exists());

        let _ = fs::remove_dir_all(&parent);
    }

    #[test]
    fn optional_manifest_mode_is_off_by_default_and_records_when_enabled() {
        let dir = temp_dir("manifest-mode");
        let archive1 = make_zip(&[("a.txt", b"hello"), ("sub/b.txt", b"world")]);
        let mut cursor1 = std::io::Cursor::new(&archive1);

        // Default mode creates no manifest file.
        selective_update_from_reader(
            &mut cursor1,
            archive1.len() as u64,
            &dir,
            &SelectiveOptions::default(),
            &Progress::silent(),
        )
        .unwrap();
        assert!(!crate::manifest::InstallManifest::path(&dir).exists());

        // Enabled manifest mode records installed files.
        cursor1.set_position(0);
        let mut opts = SelectiveOptions {
            use_manifest: true,
            ..Default::default()
        };
        selective_update_from_reader(
            &mut cursor1,
            archive1.len() as u64,
            &dir,
            &opts,
            &Progress::silent(),
        )
        .unwrap();
        let loaded = crate::manifest::InstallManifest::load(&dir)
            .unwrap()
            .expect("manifest should be written when use_manifest=true");
        assert!(loaded.entries.contains_key(Path::new("a.txt")));
        assert!(loaded.entries.contains_key(Path::new("sub/b.txt")));

        // Subsequent update with a smaller archive still uses the same default
        // deletion warning/confirmation flow and ignores the manifest file itself.
        let archive2 = make_zip(&[("a.txt", b"hello")]);
        let mut cursor2 = std::io::Cursor::new(&archive2);
        let err = selective_update_from_reader(
            &mut cursor2,
            archive2.len() as u64,
            &dir,
            &opts,
            &Progress::silent(),
        )
        .unwrap_err();
        assert!(matches!(
            err,
            UpdateError::DeletionNotConfirmed(d) if d.files == vec![PathBuf::from("sub/b.txt")]
        ));

        cursor2.set_position(0);
        opts.deletion.confirm_delete = true;
        selective_update_from_reader(
            &mut cursor2,
            archive2.len() as u64,
            &dir,
            &opts,
            &Progress::silent(),
        )
        .unwrap();
        let updated = crate::manifest::InstallManifest::load(&dir)
            .unwrap()
            .unwrap();
        assert!(updated.entries.contains_key(Path::new("a.txt")));
        assert!(!updated.entries.contains_key(Path::new("sub/b.txt")));

        let _ = fs::remove_dir_all(&dir);
    }
}
