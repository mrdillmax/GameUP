//! Integrity verification and repair (SPEC C12).
//!
//! Compares an installed target against an archive, torrent, or folder share
//! and reports missing files, size mismatches, and CRC/content mismatches.
//! Repair reuses the existing selective/host-archive/fallback pipelines and
//! never deletes unrelated local files.

use crate::diff::{ChangeReason, DeletionOptions};
use crate::reinstall::{self, ArchiveFormat, ReinstallOptions};
use crate::share::{self, ShareCode, ShareOptions, SharePlan, ShareProgress, ShareUpdateReport};
use crate::torrent::{self, TorrentConfig, TorrentReader, TorrentSourceSpec};
use crate::updater::{self, PlanSummary, PlannedChange, Progress, SelectiveOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

#[derive(Debug, thiserror::Error)]
pub enum VerifyError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error(transparent)]
    Update(#[from] updater::UpdateError),
    #[error(transparent)]
    Reinstall(#[from] reinstall::ReinstallError),
    #[error(transparent)]
    Torrent(#[from] torrent::TorrentError),
    #[error(transparent)]
    Share(#[from] share::ShareError),
}

/// One integrity problem found while verifying the target.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VerifyProblem {
    Missing {
        path: PathBuf,
    },
    SizeMismatch {
        path: PathBuf,
        expected_size: u64,
        local_size: u64,
    },
    CrcMismatch {
        path: PathBuf,
        expected_crc32: u32,
        local_crc32: u32,
    },
    /// A folder-share piece hash differed but no CRC metadata is available.
    ContentMismatch {
        path: PathBuf,
        expected_size: u64,
    },
}

impl VerifyProblem {
    pub fn path(&self) -> &Path {
        match self {
            VerifyProblem::Missing { path }
            | VerifyProblem::SizeMismatch { path, .. }
            | VerifyProblem::CrcMismatch { path, .. }
            | VerifyProblem::ContentMismatch { path, .. } => path,
        }
    }

    pub fn label(&self) -> &'static str {
        match self {
            VerifyProblem::Missing { .. } => "MISSING",
            VerifyProblem::SizeMismatch { .. } => "SIZE",
            VerifyProblem::CrcMismatch { .. } => "CRC",
            VerifyProblem::ContentMismatch { .. } => "CONTENT",
        }
    }

    pub fn detail(&self) -> String {
        match self {
            VerifyProblem::Missing { .. } => "file is missing or not a regular file".into(),
            VerifyProblem::SizeMismatch {
                expected_size,
                local_size,
                ..
            } => format!("expected {expected_size} bytes, local file has {local_size} bytes"),
            VerifyProblem::CrcMismatch {
                expected_crc32,
                local_crc32,
                ..
            } => format!("expected CRC32 {expected_crc32:08x}, local file has {local_crc32:08x}"),
            VerifyProblem::ContentMismatch { expected_size, .. } => {
                format!("content differs from the shared layout ({expected_size} bytes expected)")
            }
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct VerificationReport {
    pub checked_files: usize,
    pub problems: Vec<VerifyProblem>,
}

impl VerificationReport {
    pub fn is_clean(&self) -> bool {
        self.problems.is_empty()
    }

    pub fn problem_count(&self) -> usize {
        self.problems.len()
    }
}

fn problem_from_change(change: &PlannedChange) -> VerifyProblem {
    match change.reason {
        ChangeReason::Missing => VerifyProblem::Missing {
            path: change.path.clone(),
        },
        ChangeReason::SizeMismatch { local_size } => VerifyProblem::SizeMismatch {
            path: change.path.clone(),
            expected_size: change.uncompressed_size,
            local_size,
        },
        ChangeReason::CrcMismatch { local_crc32 } => VerifyProblem::CrcMismatch {
            path: change.path.clone(),
            expected_crc32: change.crc32,
            local_crc32,
        },
    }
}

/// Build a verification report from a plan computed by the existing diff
/// pipeline (ZIP archive/torrent or listed 7z/RAR archive).
pub fn from_plan(plan: &PlanSummary) -> VerificationReport {
    VerificationReport {
        checked_files: plan.unchanged_count + plan.changed.len(),
        problems: plan.changed.iter().map(problem_from_change).collect(),
    }
}

/// Build a verification report from a folder-share plan.
pub fn from_share_plan(plan: &SharePlan) -> VerificationReport {
    let problems = plan
        .changed
        .iter()
        .map(|change| match change.reason {
            share::ShareChangeReason::Missing => VerifyProblem::Missing {
                path: change.path.clone(),
            },
            share::ShareChangeReason::SizeMismatch => VerifyProblem::SizeMismatch {
                path: change.path.clone(),
                expected_size: change.size,
                local_size: change.old_size,
            },
            share::ShareChangeReason::ContentMismatch => VerifyProblem::ContentMismatch {
                path: change.path.clone(),
                expected_size: change.size,
            },
        })
        .collect();
    VerificationReport {
        checked_files: plan.unchanged_count + plan.changed.len(),
        problems,
    }
}

fn verify_options(mut options: SelectiveOptions) -> SelectiveOptions {
    options.delete_orphans = false;
    options.deletion = DeletionOptions::default();
    options
}

fn verify_share_options(options: &ShareOptions) -> ShareOptions {
    let mut options = options.clone();
    options.delete_orphans = false;
    options.deletion = DeletionOptions::default();
    options
}

fn verify_reinstall_options(mut options: ReinstallOptions) -> ReinstallOptions {
    options.deletion = DeletionOptions::default();
    options
}

/// Check a local archive (ZIP, 7z, or RAR) against an installed target.
pub fn verify_local_archive(
    archive: &Path,
    target: &Path,
    options: &SelectiveOptions,
    reinstall_options: &ReinstallOptions,
    progress: &Progress,
) -> Result<VerificationReport, VerifyError> {
    let format = reinstall::detect_format(archive)?;
    match format {
        ArchiveFormat::Zip if reinstall::can_selectively_update_archive(&format, archive) => {
            let result = updater::plan_from_local_archive(
                archive,
                target,
                &verify_options(options.clone()),
                progress,
            )?;
            Ok(from_plan(&result.plan))
        }
        _ => {
            let plan = reinstall::plan_reinstall(
                archive,
                target,
                &verify_reinstall_options(reinstall_options.clone()),
            )?;
            Ok(from_plan(&plan.plan))
        }
    }
}

fn torrent_format(reader: &mut TorrentReader) -> std::io::Result<Option<ArchiveFormat>> {
    if let Some(format) = reinstall::format_from_name(&reader.file_name) {
        return Ok(Some(format));
    }
    let mut magic = [0u8; 6];
    let n = reader.read(&mut magic)?;
    reader.seek(SeekFrom::Start(0))?;
    Ok(reinstall::detect_format_magic(&magic[..n]))
}

/// Download a non-ZIP torrent archive to the work directory so its listing can
/// be compared against the target without modifying the target.
fn download_torrent_for_listing(
    mut reader: TorrentReader,
    save_dir: &Path,
) -> Result<PathBuf, VerifyError> {
    let full_path = save_dir.join(format!(
        "{}.verify-{}",
        reader.file_name,
        std::process::id()
    ));
    let copy = (|| -> std::io::Result<()> {
        let mut out = std::fs::File::create(&full_path)?;
        let mut buf = vec![0u8; 1024 * 1024];
        loop {
            let n = reader.read(&mut buf)?;
            if n == 0 {
                break;
            }
            out.write_all(&buf[..n])?;
        }
        out.flush()
    })();
    if let Err(err) = copy {
        let _ = std::fs::remove_file(&full_path);
        return Err(err.into());
    }
    Ok(full_path)
}

/// Check a torrent archive (ZIP selectively, 7z/RAR by downloading the archive
/// for listing) against the installed target.
pub fn verify_torrent(
    spec: TorrentSourceSpec,
    config: TorrentConfig,
    target: &Path,
    options: &SelectiveOptions,
    reinstall_options: &ReinstallOptions,
    progress: &Progress,
) -> Result<VerificationReport, VerifyError> {
    let save_dir = config.save_dir.clone();
    let mut reader = TorrentReader::open(spec, config)?;
    let format = torrent_format(&mut reader)?;
    if format == Some(ArchiveFormat::Zip) {
        let result = updater::plan_from_open_torrent(
            reader,
            target,
            &verify_options(options.clone()),
            progress,
        )?;
        return Ok(from_plan(&result.plan));
    }
    let full_path = download_torrent_for_listing(reader, &save_dir)?;
    let result = reinstall::plan_reinstall(
        &full_path,
        target,
        &verify_reinstall_options(reinstall_options.clone()),
    );
    let _ = std::fs::remove_file(&full_path);
    Ok(from_plan(&result?.plan))
}

/// Check a folder share code against the installed target.
pub fn verify_share_code(
    code: &ShareCode,
    config: TorrentConfig,
    target: &Path,
    options: &ShareOptions,
    progress: &ShareProgress,
) -> Result<VerificationReport, VerifyError> {
    let options = verify_share_options(options);
    let plan = share::plan_share_update(code, config, target, &options, progress)?;
    Ok(from_share_plan(&plan))
}

/// Repair a local archive target through the existing selective/fallback
/// pipeline, updating only missing/modified files (no orphan deletion).
pub fn repair_local_archive(
    archive: &Path,
    target: &Path,
    options: &SelectiveOptions,
    reinstall_options: &ReinstallOptions,
    progress: &Progress,
) -> Result<(), VerifyError> {
    let options = verify_options(options.clone());
    let mut reinstall_options = verify_reinstall_options(reinstall_options.clone());
    reinstall_options.deletion.confirm_delete = false;
    let format = reinstall::detect_format(archive)?;
    match format {
        ArchiveFormat::Zip if reinstall::can_selectively_update_archive(&format, archive) => {
            updater::selective_update_from_archive(archive, target, &options, progress)?;
        }
        _ => {
            // The fallback replaces the whole directory; keep every local file
            // that is not part of the archive so repair touches only archive
            // files.
            let plan = reinstall::plan_reinstall(archive, target, &reinstall_options)?;
            reinstall_options.deletion.keep_files = plan.plan.delete_files.into_iter().collect();
            reinstall::reinstall_archive(archive, target, &reinstall_options, progress)?;
        }
    }
    Ok(())
}

/// Repair a torrent target (ZIP selective; 7z/RAR clean reinstall fallback)
/// without deleting unrelated local files.
pub fn repair_torrent(
    spec: TorrentSourceSpec,
    config: TorrentConfig,
    target: &Path,
    options: &SelectiveOptions,
    reinstall_options: &ReinstallOptions,
    progress: &Progress,
) -> Result<(), VerifyError> {
    let options = verify_options(options.clone());
    let mut reinstall_options = verify_reinstall_options(reinstall_options.clone());
    let save_dir = config.save_dir.clone();
    let mut reader = TorrentReader::open(spec.clone(), config.clone())?;
    let format = torrent_format(&mut reader)?;
    if format == Some(ArchiveFormat::Zip) {
        drop(reader);
        updater::selective_update_from_torrent(spec, config, target, &options, progress)?;
        return Ok(());
    }
    let full_path = download_torrent_for_listing(reader, &save_dir)?;
    let plan_result = reinstall::plan_reinstall(&full_path, target, &reinstall_options);
    if let Ok(plan) = &plan_result {
        reinstall_options.deletion.keep_files = plan.plan.delete_files.iter().cloned().collect();
    }
    let result = plan_result
        .map(|_| ())
        .map_err(VerifyError::from)
        .and_then(|_| {
            reinstall::reinstall_archive(&full_path, target, &reinstall_options, progress)
                .map(|_| ())
                .map_err(VerifyError::from)
        });
    let _ = std::fs::remove_file(&full_path);
    result
}

/// Repair a folder-share target, downloading only differing pieces and writing
/// only changed files.
pub fn repair_share_code(
    code: &ShareCode,
    config: TorrentConfig,
    target: &Path,
    options: &ShareOptions,
    progress: &ShareProgress,
) -> Result<ShareUpdateReport, VerifyError> {
    let options = verify_share_options(options);
    Ok(share::receive_share_update(
        code, config, target, &options, progress,
    )?)
}
