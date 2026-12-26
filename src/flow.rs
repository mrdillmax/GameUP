//! Front-end-agnostic update/install flow shared by the TUI and the GUI:
//! the request/outcome data types and the plan/run worker bodies that run
//! against the library core. Front-ends own their state; they build a
//! [`RunRequest`] and execute these bodies on worker threads.

use crate::diff::DeletionOptions;
use crate::disk::DiskBudgetOptions;
use crate::filter::{FilterError, FilterOptions};
use crate::fingerprint::{self, FingerprintError};
use crate::format::human;
use crate::lt::NetworkLimits;
use crate::reinstall::{self, ArchiveFormat, ReinstallOptions, ReinstallReport, ToolConfig};
use crate::share::{
    self, PreparedShare, ShareCode, ShareEvent, ShareInfo, ShareOptions, SharePlan, ShareProgress,
    ShareUpdateReport,
};
use crate::torrent::{self, Seeder, TorrentConfig, TorrentReader, TorrentSourceSpec};
use crate::updater::{
    self, PlanSummary, Progress, SelectiveOptions, UpdateEvent, UpdateOutcome, UpdateReport,
};
use crate::verify::{self, VerificationReport};
use std::collections::BTreeSet;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

/// Default timeout for torrent metadata/piece waits (seconds), matching the
/// CLI default.
const TORRENT_TIMEOUT_SECS: u64 = 600;

/// Errors from the shared plan/run workers. Front-ends stringify them at the
/// worker boundary for their display-oriented error screens.
#[derive(Debug, thiserror::Error)]
pub enum FlowError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error(transparent)]
    Torrent(#[from] crate::torrent::TorrentError),
    #[error(transparent)]
    Reinstall(#[from] crate::reinstall::ReinstallError),
    #[error(transparent)]
    Update(#[from] crate::updater::UpdateError),
    #[error(transparent)]
    Share(#[from] crate::share::ShareError),
    #[error(transparent)]
    Verify(#[from] crate::verify::VerifyError),
    #[error("http(s) URLs are not fetched directly; use a .torrent file or a magnet URI")]
    HttpUrlNotSupported,
    #[error("cannot read torrent file '{path}': {source}")]
    TorrentFile {
        path: String,
        #[source]
        source: std::io::Error,
    },
    #[error("the {phase} needs a work directory")]
    MissingWorkDir {
        /// Which phase needed the directory (`torrent plan`/`torrent run`).
        phase: &'static str,
    },
    #[error("cannot pick a free local port: {0}")]
    PickPort(std::io::Error),
    #[error(transparent)]
    Filter(#[from] FilterError),
    #[error("--include/--exclude filters apply to archive/torrent sources, not share codes")]
    FiltersNotSupportedForShare,
    #[error(transparent)]
    Fingerprint(#[from] FingerprintError),
    #[error("--sha256 verification applies to local archive files and share codes, not torrent sources")]
    Sha256NotSupportedForTorrent,
}

/// Action chosen from the main menu; drives the install target-directory
/// check.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    /// Update an existing directory from an archive/torrent.
    Update,
    /// Install into a new or empty directory.
    Install,
    /// Verify an installed directory and optionally repair affected files.
    Verify,
}

/// Source kind selected on the source screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SourceMode {
    /// Local `.zip`/`.7z`/`.rar` file.
    Archive,
    /// `.torrent` file or magnet URI.
    Torrent,
    /// Copyable `gameup://share/1/...` share code from a folder share.
    ShareCode,
}

/// Result of checking the install target directory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TargetState {
    /// Directory does not exist (fresh install).
    Missing,
    /// Directory exists and is empty.
    Empty,
    /// Directory exists and is not empty.
    NonEmpty,
    /// Path exists but is not a directory.
    NotADirectory,
    /// The check failed.
    Error(String),
}

/// Sender-side folder-share request: the folder, excluded entries, torrent
/// piece size, listen port, and optional network toggles.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShareRequest {
    pub folder: PathBuf,
    pub excluded: BTreeSet<PathBuf>,
    pub piece_size: u32,
    pub port: u16,
    pub dht: bool,
    pub lsd: bool,
    /// Download rate limit in bytes per second (`0` = unlimited).
    pub download_limit: u32,
    /// Upload rate limit in bytes per second (`0` = unlimited).
    pub upload_limit: u32,
    /// Maximum peer connections (`0` = default).
    pub max_connections: u32,
    /// Address written into the share code; `None` auto-detects the local IP.
    pub peer_ip: Option<String>,
}

impl Default for ShareRequest {
    fn default() -> Self {
        Self {
            folder: PathBuf::new(),
            excluded: BTreeSet::new(),
            piece_size: 0,
            port: 6881,
            dht: false,
            lsd: false,
            download_limit: 0,
            upload_limit: 0,
            max_connections: 0,
            peer_ip: None,
        }
    }
}

/// Live seeding status shown by the sender's share screen.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ShareStatus {
    pub peers: i32,
    pub uploaded: u64,
    pub state: String,
}

/// Events emitted by the sender's background share worker.
#[derive(Debug, Clone)]
pub enum ShareSessionEvent {
    /// The torrent is built and the seeder is listening; the code is ready.
    Ready(ShareInfo),
    /// Periodic seeding status (peer count, upload, state).
    Status(ShareStatus),
}

/// Build the torrent and share code for a folder share without seeding yet.
pub fn prepare_share(req: &ShareRequest) -> Result<PreparedShare, FlowError> {
    Ok(share::build_share(
        &req.folder,
        &req.excluded,
        req.piece_size,
        req.port,
        req.peer_ip.as_deref(),
    )?)
}

/// Human-readable libtorrent state code (see `native/lt_shim.cpp`).
fn share_state_label(code: i32) -> &'static str {
    match code {
        1 => "checking",
        2 => "fetching metadata",
        3 => "downloading",
        4 => "finished",
        5 => "seeding",
        _ => "idle",
    }
}

/// Seed a prepared folder share until `stopping` is set, reporting readiness
/// and periodic status through `on_event`. Dropping the seeder on return ends
/// the session cleanly.
pub fn run_share(
    prepared: &PreparedShare,
    req: &ShareRequest,
    stopping: &AtomicBool,
    mut on_event: impl FnMut(ShareSessionEvent),
) -> Result<(), FlowError> {
    let save_dir = prepared
        .folder
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."))
        .to_path_buf();
    let mut seeder = Seeder::start_in_with_limits(
        prepared.build.torrent.clone(),
        &save_dir,
        req.port,
        req.dht,
        req.lsd,
        NetworkLimits {
            download_limit: req.download_limit,
            upload_limit: req.upload_limit,
            max_connections: req.max_connections,
        },
    )?;
    on_event(ShareSessionEvent::Ready(prepared.info.clone()));
    let mut last: Option<(i32, u64, String)> = None;
    while !stopping.load(Ordering::Relaxed) {
        seeder.tick();
        for _ in seeder.drain_events() {}
        let st = seeder.status();
        let status = ShareStatus {
            peers: st.num_peers,
            uploaded: st.total_payload_upload.max(0) as u64,
            state: share_state_label(st.state).to_string(),
        };
        let key = (status.peers, status.uploaded, status.state.clone());
        if last.as_ref() != Some(&key) {
            on_event(ShareSessionEvent::Status(status));
            last = Some(key);
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    Ok(())
}

/// Snapshot of the whole form, built by a front-end when it asks for a plan
/// or a run.
#[derive(Debug, Clone, PartialEq)]
pub struct RunRequest {
    pub action: Action,
    pub source_mode: SourceMode,
    pub source: String,
    pub target: PathBuf,
    pub prefix: Option<String>,
    pub force_reinstall: bool,
    pub manifest: bool,
    pub history: bool,
    pub delete_orphans: bool,
    /// Low-space mode already confirmed through the risk dialog.
    pub low_space: bool,
    /// Set once the user confirmed the deletion dialog on the plan screen.
    pub confirm_delete: bool,
    /// Local files the user chose to keep instead of deleting.
    pub keep_files: BTreeSet<PathBuf>,
    pub dht: bool,
    pub lsd: bool,
    pub peers: Vec<String>,
    /// Download limit in KiB/s (`0` = unlimited).
    pub download_limit_kib: u32,
    /// Upload limit in KiB/s (`0` = unlimited).
    pub upload_limit_kib: u32,
    /// Maximum peer connections (`0` = default).
    pub max_connections: u32,
    /// TCP listen port (`0` = pick a free local port).
    pub listen_port: u16,
    /// Opt-in include filter globs (empty = all entries).
    pub include_filters: Vec<String>,
    /// Opt-in exclude filter globs (empty = none excluded).
    pub exclude_filters: Vec<String>,
    /// Optional expected SHA-256 fingerprint verified before planning,
    /// extracting, or repairing (SPEC C20).
    pub expected_sha256: Option<String>,
}

/// Result of the plan phase, ready for review on the plan screen.
#[derive(Debug, Clone)]
pub enum PlanOutcome {
    /// Selective ZIP plan.
    Selective { plan: PlanSummary },
    /// Full clean reinstall (7z/RAR or forced).
    Reinstall {
        plan: PlanSummary,
        format: String,
        reason: String,
    },
    /// Non-ZIP archive in a torrent: the exact list needs the archive itself,
    /// so only a notice is shown.
    TorrentNonZip { message: String },
    /// Receiver plan for a folder share code.
    Share(Box<SharePlan>),
}

impl PlanOutcome {
    pub fn plan(&self) -> Option<&PlanSummary> {
        match self {
            PlanOutcome::Selective { plan } | PlanOutcome::Reinstall { plan, .. } => Some(plan),
            PlanOutcome::TorrentNonZip { .. } | PlanOutcome::Share(_) => None,
        }
    }

    /// Local files absent from the new content (scheduled for deletion
    /// unless kept).
    pub fn delete_files(&self) -> &[std::path::PathBuf] {
        match self {
            PlanOutcome::Selective { plan } | PlanOutcome::Reinstall { plan, .. } => {
                &plan.delete_files
            }
            PlanOutcome::Share(plan) => &plan.delete_list.files,
            PlanOutcome::TorrentNonZip { .. } => &[],
        }
    }

    pub fn change_count(&self) -> usize {
        match self {
            PlanOutcome::Share(plan) => plan.changed.len(),
            _ => self.plan().map(|p| p.changed.len()).unwrap_or(0),
        }
    }

    pub fn delete_count(&self) -> usize {
        self.delete_files().len()
    }

    pub fn is_reinstall(&self) -> bool {
        matches!(self, PlanOutcome::Reinstall { .. })
    }

    /// SHA-256 fingerprint of the source (archive file or share code info
    /// dictionary), when available.
    pub fn sha256(&self) -> Option<&str> {
        match self {
            PlanOutcome::Selective { plan } | PlanOutcome::Reinstall { plan, .. } => {
                plan.archive_sha256.as_deref()
            }
            PlanOutcome::Share(plan) => Some(plan.meta.sha256.as_str()),
            PlanOutcome::TorrentNonZip { .. } => None,
        }
    }
}

/// Result of the run phase, ready for the result screen.
#[derive(Debug, Clone)]
pub enum RunOutcome {
    Selective(UpdateReport),
    Reinstall(ReinstallReport),
    Share(ShareUpdateReport),
}

/// Resolve the torrent source string like the CLI: magnet URIs pass through,
/// http(s) is rejected, anything else is read as a `.torrent` file.
pub fn torrent_spec(source: &str) -> Result<TorrentSourceSpec, FlowError> {
    if source.starts_with("magnet:") {
        Ok(TorrentSourceSpec::Magnet(source.to_string()))
    } else if source.starts_with("http://") || source.starts_with("https://") {
        Err(FlowError::HttpUrlNotSupported)
    } else {
        std::fs::read(source)
            .map(TorrentSourceSpec::Bytes)
            .map_err(|source_err| FlowError::TorrentFile {
                path: source.to_string(),
                source: source_err,
            })
    }
}

fn history_options(req: &RunRequest) -> crate::history::HistoryOptions {
    crate::history::HistoryOptions {
        enabled: req.history,
        root: None,
    }
}

/// Map a run request onto the core selective-update options. A front-end only
/// sets `low_space` after the risk confirmation, so both disk flags derive
/// from it.
pub fn selective_options(req: &RunRequest) -> SelectiveOptions {
    SelectiveOptions {
        include_prefix: req.prefix.clone(),
        delete_orphans: req.delete_orphans,
        deletion: DeletionOptions {
            keep_files: req.keep_files.clone(),
            confirm_delete: req.confirm_delete,
        },
        use_manifest: req.manifest,
        history: history_options(req),
        disk: disk_options(req),
        filters: filter_options(req),
    }
}

/// Map a run request onto the core reinstall options.
pub fn reinstall_options(req: &RunRequest) -> ReinstallOptions {
    ReinstallOptions {
        include_prefix: req.prefix.clone(),
        tools: ToolConfig::default(),
        deletion: DeletionOptions {
            keep_files: req.keep_files.clone(),
            confirm_delete: req.confirm_delete,
        },
        use_manifest: req.manifest,
        history: history_options(req),
        disk: disk_options(req),
        filters: filter_options(req),
    }
}

fn filter_options(req: &RunRequest) -> FilterOptions {
    FilterOptions {
        include: req.include_filters.clone(),
        exclude: req.exclude_filters.clone(),
    }
}

/// Validate opt-in filters before planning or touching anything; share-code
/// sources have no archive entries to filter.
fn validate_request_filters(req: &RunRequest) -> Result<(), FlowError> {
    let filters = filter_options(req);
    filters.validate()?;
    if req.source_mode == SourceMode::ShareCode && filters.is_active() {
        return Err(FlowError::FiltersNotSupportedForShare);
    }
    Ok(())
}

fn disk_options(req: &RunRequest) -> DiskBudgetOptions {
    DiskBudgetOptions {
        low_space_mode: req.low_space,
        confirm_low_space_risk: req.low_space,
        available_space_override: None,
    }
}

/// Map a run request onto the core share-receiver options.
pub fn share_options(req: &RunRequest) -> ShareOptions {
    ShareOptions {
        deletion: DeletionOptions {
            keep_files: req.keep_files.clone(),
            confirm_delete: req.confirm_delete,
        },
        delete_orphans: req.delete_orphans,
        use_manifest: req.manifest,
        history: history_options(req),
        disk: disk_options(req),
    }
}

/// Adapt the share receiver's events to the shared working-state event
/// stream used by the front-ends.
fn share_progress(progress: &Progress) -> ShareProgress {
    let progress = progress.clone();
    ShareProgress::new(move |event: &ShareEvent| {
        let mapped = match event {
            ShareEvent::Metadata {
                total_size: archive_size,
                piece_length,
                num_pieces: pieces_total,
                ..
            } => Some(UpdateEvent::TorrentMetadata {
                archive_size: *archive_size,
                piece_length: *piece_length,
                pieces_total: *pieces_total,
            }),
            ShareEvent::DeletionWarning { files } => Some(UpdateEvent::DeletionWarning {
                files: files.clone(),
            }),
            ShareEvent::FileStarted {
                index,
                total,
                path,
                size,
            } => Some(UpdateEvent::FileStarted {
                index: *index,
                total: *total,
                path: path.clone(),
                compressed_size: *size,
                uncompressed_size: *size,
            }),
            ShareEvent::FileFinished {
                index,
                total,
                path,
                size,
            } => Some(UpdateEvent::FileFinished {
                index: *index,
                total: *total,
                path: path.clone(),
                uncompressed_size: *size,
            }),
            ShareEvent::FileDeleted { path } => {
                Some(UpdateEvent::FileDeleted { path: path.clone() })
            }
            ShareEvent::FileKept { path } => Some(UpdateEvent::FileKept { path: path.clone() }),
            ShareEvent::Plan(_) | ShareEvent::Complete(_) => None,
        };
        if let Some(event) = mapped {
            progress.emit(&event);
        }
    })
}

/// Classify the install target directory before planning.
pub fn check_target(path: &Path) -> TargetState {
    match std::fs::metadata(path) {
        Ok(meta) if meta.is_dir() => match std::fs::read_dir(path) {
            Ok(mut entries) => {
                if entries.next().is_some() {
                    TargetState::NonEmpty
                } else {
                    TargetState::Empty
                }
            }
            Err(err) => TargetState::Error(err.to_string()),
        },
        Ok(_) => TargetState::NotADirectory,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => TargetState::Missing,
        Err(err) => TargetState::Error(err.to_string()),
    }
}

fn torrent_config(req: &RunRequest, save_dir: &Path) -> Result<TorrentConfig, FlowError> {
    let listen_port = if req.listen_port == 0 {
        torrent::pick_free_port().map_err(FlowError::PickPort)?
    } else {
        req.listen_port
    };
    Ok(TorrentConfig {
        save_dir: save_dir.to_path_buf(),
        listen_port,
        initial_peers: req.peers.clone(),
        enable_dht: req.dht,
        enable_lsd: req.lsd,
        enable_upnp: false,
        download_limit: req.download_limit_kib.saturating_mul(1024),
        upload_limit: req.upload_limit_kib.saturating_mul(1024),
        max_connections: req.max_connections,
        timeout: Duration::from_secs(TORRENT_TIMEOUT_SECS),
        ..TorrentConfig::default()
    })
}

/// Identify the archive in a torrent by its file name, falling back to the
/// leading magic bytes for unknown names.
fn torrent_format(reader: &mut TorrentReader) -> std::io::Result<Option<ArchiveFormat>> {
    if let Some(format) = reinstall::format_from_name(&reader.file_name) {
        return Ok(Some(format));
    }
    let mut magic = [0u8; 6];
    let n = reader.read(&mut magic)?;
    reader.seek(SeekFrom::Start(0))?;
    Ok(reinstall::detect_format_magic(&magic[..n]))
}

fn expected_sha256_opt(req: &RunRequest) -> Option<&str> {
    req.expected_sha256
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

fn verify_expected_sha256_for_request(
    req: &RunRequest,
    source: &Path,
    compute_when_absent: bool,
) -> Result<Option<String>, FlowError> {
    let expected = expected_sha256_opt(req);
    match req.source_mode {
        SourceMode::Archive => {
            if let Some(expected) = expected {
                Ok(Some(fingerprint::verify_file_sha256(source, expected)?))
            } else if compute_when_absent {
                Ok(Some(fingerprint::compute_file_sha256(source)?))
            } else {
                Ok(None)
            }
        }
        SourceMode::ShareCode => {
            if let Some(expected) = expected {
                let code = ShareCode::decode(&req.source)?;
                Ok(Some(fingerprint::verify_sha256_match(
                    expected,
                    code.sha256(),
                )?))
            } else {
                Ok(None)
            }
        }
        SourceMode::Torrent => {
            if expected.is_some() {
                Err(FlowError::Sha256NotSupportedForTorrent)
            } else {
                Ok(None)
            }
        }
    }
}

/// The plan phase: exactly what `cmd_plan` does, reported as a `PlanOutcome`.
pub fn plan_work(
    req: &RunRequest,
    save_dir: Option<&Path>,
    progress: &Progress,
) -> Result<PlanOutcome, FlowError> {
    validate_request_filters(req)?;
    let selective = selective_options(req);
    let source = PathBuf::from(&req.source);
    let archive_sha256 = verify_expected_sha256_for_request(req, &source, true)?;
    match req.source_mode {
        SourceMode::Archive => {
            let format = reinstall::detect_format(&source)?;
            if format == ArchiveFormat::Zip && !req.force_reinstall {
                let mut result =
                    updater::plan_from_local_archive(&source, &req.target, &selective, progress)?;
                result.plan.archive_sha256 = archive_sha256;
                Ok(PlanOutcome::Selective { plan: result.plan })
            } else {
                let mut plan =
                    reinstall::plan_reinstall(&source, &req.target, &reinstall_options(req))?;
                plan.plan.archive_sha256 = archive_sha256;
                Ok(PlanOutcome::Reinstall {
                    plan: plan.plan,
                    format: plan.format.label().to_string(),
                    reason: plan.reason,
                })
            }
        }
        SourceMode::Torrent => {
            let spec = torrent_spec(&req.source)?;
            let config = torrent_config(
                req,
                save_dir.ok_or(FlowError::MissingWorkDir {
                    phase: "torrent plan",
                })?,
            )?;
            let mut reader = TorrentReader::open(spec, config)?;
            let format = torrent_format(&mut reader)?;
            if format == Some(ArchiveFormat::Zip) && !req.force_reinstall {
                let result =
                    updater::plan_from_open_torrent(reader, &req.target, &selective, progress)?;
                Ok(PlanOutcome::Selective { plan: result.plan })
            } else {
                Ok(PlanOutcome::TorrentNonZip {
                    message: non_zip_message(format.as_ref(), req, reader.total_size),
                })
            }
        }
        SourceMode::ShareCode => {
            let code = ShareCode::decode(&req.source)?;
            let config = torrent_config(
                req,
                save_dir.ok_or(FlowError::MissingWorkDir {
                    phase: "share plan",
                })?,
            )?;
            let share_progress = share_progress(progress);
            let plan = share::plan_share_update(
                &code,
                config,
                &req.target,
                &share_options(req),
                &share_progress,
            )?;
            Ok(PlanOutcome::Share(Box::new(plan)))
        }
    }
}

/// The run phase: exactly what `cmd_update`/`cmd_install` do, reported as a
/// `RunOutcome`.
pub fn run_work(
    req: &RunRequest,
    save_dir: Option<&Path>,
    progress: &Progress,
) -> Result<RunOutcome, FlowError> {
    validate_request_filters(req)?;
    let selective = selective_options(req);
    let source = PathBuf::from(&req.source);
    verify_expected_sha256_for_request(req, &source, false)?;
    match req.source_mode {
        SourceMode::Archive => {
            let format = reinstall::detect_format(&source)?;
            if format == ArchiveFormat::Zip && !req.force_reinstall {
                let report = updater::selective_update_from_archive(
                    &source,
                    &req.target,
                    &selective,
                    progress,
                )?;
                Ok(RunOutcome::Selective(report))
            } else {
                let report = reinstall::reinstall_archive(
                    &source,
                    &req.target,
                    &reinstall_options(req),
                    progress,
                )?;
                Ok(RunOutcome::Reinstall(report))
            }
        }
        SourceMode::Torrent => {
            let spec = torrent_spec(&req.source)?;
            let config = torrent_config(
                req,
                save_dir.ok_or(FlowError::MissingWorkDir {
                    phase: "torrent run",
                })?,
            )?;
            match updater::update_from_torrent_auto(
                spec,
                config,
                &req.target,
                &selective,
                &reinstall_options(req),
                req.force_reinstall,
                progress,
            )? {
                UpdateOutcome::Selective(report) => Ok(RunOutcome::Selective(report)),
                UpdateOutcome::Reinstall(report) => Ok(RunOutcome::Reinstall(report)),
            }
        }
        SourceMode::ShareCode => {
            let code = ShareCode::decode(&req.source)?;
            let config = torrent_config(
                req,
                save_dir.ok_or(FlowError::MissingWorkDir { phase: "share run" })?,
            )?;
            let share_progress = share_progress(progress);
            let report = share::receive_share_update(
                &code,
                config,
                &req.target,
                &share_options(req),
                &share_progress,
            )?;
            Ok(RunOutcome::Share(report))
        }
    }
}

/// The notice shown when a torrent holds a non-ZIP archive: the same text
/// the CLI `plan` prints for the same case (including the disk-space line
/// when the target filesystem is known).
fn non_zip_message(format: Option<&ArchiveFormat>, req: &RunRequest, archive_size: u64) -> String {
    let label = format.map(|f| f.label()).unwrap_or("non-ZIP");
    let why = if req.force_reinstall {
        "--force-reinstall was requested"
    } else {
        "selective extraction is not possible"
    };
    let mut message = format!(
        "{label} archive in torrent: {why}, so `update` will download the full archive and \
         perform a clean reinstall (old target folder removed, archive fully unpacked). Showing \
         the exact change list requires the archive; run `gameup update` (or `gameup plan \
         --archive <path>` on a downloaded copy)."
    );
    if let Some(space) = crate::disk::disk_space_for_path(std::path::Path::new(&req.target)) {
        message.push_str(&format!(
            "\nDisk space: {} free of {} on target filesystem; full archive is {} (unpacked \
             size is checked during extraction).",
            human(space.available),
            human(space.total),
            human(archive_size)
        ));
    }
    let filters = filter_options(req);
    if filters.is_active() {
        message.push_str(&format!(
            "\nFilters: {}\nWarning: {}",
            filters.describe(),
            crate::filter::PARTIAL_WARNING
        ));
    }
    message
}

/// The verify phase: check the target against the selected source, reported
/// as a [`VerificationReport`]. No files are modified.
pub fn verify_work(
    req: &RunRequest,
    save_dir: Option<&Path>,
    progress: &Progress,
) -> Result<VerificationReport, FlowError> {
    validate_request_filters(req)?;
    let selective = selective_options(req);
    let reinstall = reinstall_options(req);
    let source = PathBuf::from(&req.source);
    verify_expected_sha256_for_request(req, &source, false)?;
    match req.source_mode {
        SourceMode::Archive => Ok(verify::verify_local_archive(
            &source,
            &req.target,
            &selective,
            &reinstall,
            progress,
        )?),
        SourceMode::Torrent => {
            let spec = torrent_spec(&req.source)?;
            let config = torrent_config(
                req,
                save_dir.ok_or(FlowError::MissingWorkDir {
                    phase: "torrent verify",
                })?,
            )?;
            Ok(verify::verify_torrent(
                spec,
                config,
                &req.target,
                &selective,
                &reinstall,
                progress,
            )?)
        }
        SourceMode::ShareCode => {
            let code = ShareCode::decode(&req.source)?;
            let config = torrent_config(
                req,
                save_dir.ok_or(FlowError::MissingWorkDir {
                    phase: "share verify",
                })?,
            )?;
            let share_progress = share_progress(progress);
            Ok(verify::verify_share_code(
                &code,
                config,
                &req.target,
                &share_options(req),
                &share_progress,
            )?)
        }
    }
}

/// Repair missing/modified files through the selective/fallback pipeline and
/// then verify again, returning the post-repair report.
pub fn repair_verify_work(
    req: &RunRequest,
    save_dir: Option<&Path>,
    progress: &Progress,
) -> Result<VerificationReport, FlowError> {
    validate_request_filters(req)?;
    let selective = selective_options(req);
    let reinstall = reinstall_options(req);
    let source = PathBuf::from(&req.source);
    match req.source_mode {
        SourceMode::Archive => {
            verify::repair_local_archive(&source, &req.target, &selective, &reinstall, progress)?;
        }
        SourceMode::Torrent => {
            let spec = torrent_spec(&req.source)?;
            let config = torrent_config(
                req,
                save_dir.ok_or(FlowError::MissingWorkDir {
                    phase: "torrent repair",
                })?,
            )?;
            verify::repair_torrent(spec, config, &req.target, &selective, &reinstall, progress)?;
        }
        SourceMode::ShareCode => {
            let code = ShareCode::decode(&req.source)?;
            let config = torrent_config(
                req,
                save_dir.ok_or(FlowError::MissingWorkDir {
                    phase: "share repair",
                })?,
            )?;
            let share_progress = share_progress(progress);
            verify::repair_share_code(
                &code,
                config,
                &req.target,
                &share_options(req),
                &share_progress,
            )?;
        }
    }
    verify_work(req, save_dir, progress)
}
