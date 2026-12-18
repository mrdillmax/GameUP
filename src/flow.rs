//! Front-end-agnostic update/install flow shared by the TUI and the GUI:
//! the request/outcome data types and the plan/run worker bodies that run
//! against the library core. Front-ends own their state; they build a
//! [`RunRequest`] and execute these bodies on worker threads.

use crate::diff::DeletionOptions;
use crate::disk::DiskBudgetOptions;
use crate::format::human;
use crate::reinstall::{self, ArchiveFormat, ReinstallOptions, ReinstallReport, ToolConfig};
use crate::torrent::{self, TorrentConfig, TorrentReader, TorrentSourceSpec};
use crate::updater::{self, PlanSummary, Progress, SelectiveOptions, UpdateOutcome, UpdateReport};
use std::collections::BTreeSet;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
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
}

/// Action chosen from the main menu; drives the install target-directory
/// check.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    /// Update an existing directory from an archive/torrent.
    Update,
    /// Install into a new or empty directory.
    Install,
}

/// Source kind selected on the source screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SourceMode {
    /// Local `.zip`/`.7z`/`.rar` file.
    Archive,
    /// `.torrent` file or magnet URI.
    Torrent,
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
}

impl PlanOutcome {
    pub fn plan(&self) -> Option<&PlanSummary> {
        match self {
            PlanOutcome::Selective { plan } | PlanOutcome::Reinstall { plan, .. } => Some(plan),
            PlanOutcome::TorrentNonZip { .. } => None,
        }
    }

    pub fn change_count(&self) -> usize {
        self.plan().map(|p| p.changed.len()).unwrap_or(0)
    }

    pub fn delete_count(&self) -> usize {
        self.plan().map(|p| p.delete_files.len()).unwrap_or(0)
    }

    pub fn is_reinstall(&self) -> bool {
        matches!(self, PlanOutcome::Reinstall { .. })
    }
}

/// Result of the run phase, ready for the result screen.
#[derive(Debug, Clone)]
pub enum RunOutcome {
    Selective(UpdateReport),
    Reinstall(ReinstallReport),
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
        disk: disk_options(req),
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
        disk: disk_options(req),
    }
}

fn disk_options(req: &RunRequest) -> DiskBudgetOptions {
    DiskBudgetOptions {
        low_space_mode: req.low_space,
        confirm_low_space_risk: req.low_space,
        available_space_override: None,
    }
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
    Ok(TorrentConfig {
        save_dir: save_dir.to_path_buf(),
        listen_port: torrent::pick_free_port().map_err(FlowError::PickPort)?,
        initial_peers: req.peers.clone(),
        enable_dht: req.dht,
        enable_lsd: req.lsd,
        enable_upnp: false,
        timeout: Duration::from_secs(TORRENT_TIMEOUT_SECS),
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

/// The plan phase: exactly what `cmd_plan` does, reported as a `PlanOutcome`.
pub fn plan_work(
    req: &RunRequest,
    save_dir: Option<&Path>,
    progress: &Progress,
) -> Result<PlanOutcome, FlowError> {
    let selective = selective_options(req);
    let source = PathBuf::from(&req.source);
    match req.source_mode {
        SourceMode::Archive => {
            let format = reinstall::detect_format(&source)?;
            if format == ArchiveFormat::Zip && !req.force_reinstall {
                let result =
                    updater::plan_from_local_archive(&source, &req.target, &selective, progress)?;
                Ok(PlanOutcome::Selective { plan: result.plan })
            } else {
                let plan =
                    reinstall::plan_reinstall(&source, &req.target, &reinstall_options(req))?;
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
    }
}

/// The run phase: exactly what `cmd_update`/`cmd_install` do, reported as a
/// `RunOutcome`.
pub fn run_work(
    req: &RunRequest,
    save_dir: Option<&Path>,
    progress: &Progress,
) -> Result<RunOutcome, FlowError> {
    let selective = selective_options(req);
    let source = PathBuf::from(&req.source);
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
    message
}
