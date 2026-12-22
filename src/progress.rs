//! UI-neutral progress state and result summaries shared by the TUI and GUI:
//! both front-ends feed the same `UpdateEvent` stream into [`WorkingState`]
//! and render the same human-readable summaries after a run.

use crate::format::{human, human_signed};
use crate::reinstall::ReinstallReport;
use crate::updater::{UpdateEvent, UpdateReport};
use std::collections::VecDeque;

/// Phase of a background worker shown on the working screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum WorkPhase {
    /// Planning (parsing, diffing, torrent metadata).
    #[default]
    Planning,
    /// Applying changes.
    Running,
}

/// State of the working screen: progress counters plus a bounded event log.
#[derive(Debug, Clone, Default)]
pub struct WorkingState {
    pub phase: WorkPhase,
    /// Recent log lines, oldest first (bounded).
    pub log: VecDeque<String>,
    /// One-line status (torrent metadata, reinstall download, ...).
    pub status_line: Option<String>,
    pub file_index: usize,
    pub file_total: usize,
    pub current_file: Option<String>,
    pub bytes_done: u64,
    pub bytes_total: u64,
}

impl WorkingState {
    const LOG_LIMIT: usize = 200;

    fn push_log(&mut self, line: impl Into<String>) {
        self.log.push_back(line.into());
        if self.log.len() > Self::LOG_LIMIT {
            self.log.pop_front();
        }
    }

    pub(crate) fn reset(&mut self, phase: WorkPhase) {
        *self = Self {
            phase,
            ..Default::default()
        };
    }

    /// Apply one progress event from a plan/run worker.
    pub fn apply_event(&mut self, event: &UpdateEvent) {
        match event {
            UpdateEvent::ParsingArchive => {
                self.push_log("Reading archive tail / central directory...");
            }
            UpdateEvent::TorrentMetadata {
                archive_size,
                piece_length,
                pieces_total,
            } => {
                let line = format!(
                    "Torrent: archive {}, {} pieces x {} ({} total)",
                    human(*archive_size),
                    pieces_total,
                    human(*piece_length),
                    human(piece_length * (*pieces_total as u64))
                );
                self.status_line = Some(line.clone());
                self.push_log(line);
            }
            UpdateEvent::Plan(plan) => {
                self.push_log(format!(
                    "Plan ready: {} new, {} modified, {} deleted, {} unchanged",
                    plan.new_files(),
                    plan.modified_files(),
                    plan.delete_files.len(),
                    plan.unchanged_count
                ));
            }
            UpdateEvent::DeletionWarning { files } => {
                self.push_log(format!(
                    "Warning: {} local file(s) absent from the archive will be deleted unless kept",
                    files.len()
                ));
            }
            UpdateEvent::FileStarted {
                index, total, path, ..
            } => {
                self.file_index = index + 1;
                self.file_total = *total;
                self.current_file = Some(path.display().to_string());
            }
            UpdateEvent::FileFinished {
                path,
                uncompressed_size,
                ..
            } => {
                self.bytes_done += uncompressed_size;
                self.push_log(format!(
                    "ok {} ({})",
                    path.display(),
                    human(*uncompressed_size)
                ));
            }
            UpdateEvent::FileDeleted { path } => {
                self.push_log(format!("deleted {}", path.display()));
            }
            UpdateEvent::FileKept { path } => {
                self.push_log(format!("kept {}", path.display()));
            }
            UpdateEvent::ReinstallDownload {
                archive_size,
                format,
            } => {
                let line = format!(
                    "{format} archive: downloading the full archive ({}) for a clean reinstall",
                    human(*archive_size)
                );
                self.status_line = Some(line.clone());
                self.push_log(line);
            }
            UpdateEvent::ReinstallPlanned { format, reason, .. } => {
                self.push_log(format!("Full reinstall ({format}): {reason}"));
            }
            UpdateEvent::ExtractStarted {
                total_entries,
                total_bytes,
            } => {
                self.bytes_total = *total_bytes;
                self.push_log(format!(
                    "Extracting full archive into staging ({total_entries} entries, {})...",
                    human(*total_bytes)
                ));
            }
            UpdateEvent::ReinstallComplete {
                extracted_entries,
                total_bytes,
            } => {
                self.bytes_done = *total_bytes;
                self.push_log(format!(
                    "Extracted {extracted_entries} entries ({}) and swapped them into place",
                    human(*total_bytes)
                ));
            }
            UpdateEvent::Complete(report) => {
                self.push_log(format!(
                    "Done: {} file(s) written ({}), {} deleted",
                    report.files_written,
                    human(report.bytes_written),
                    report.files_deleted
                ));
            }
        }
    }

    /// Human-readable progress label (file/byte counters when known).
    pub fn progress_label(&self) -> String {
        let mut parts = Vec::new();
        if self.file_total > 0 {
            parts.push(format!("file {}/{}", self.file_index, self.file_total));
        }
        if self.bytes_total > 0 {
            parts.push(format!(
                "{}/{}",
                human(self.bytes_done),
                human(self.bytes_total)
            ));
        } else if self.bytes_done > 0 {
            parts.push(human(self.bytes_done));
        }
        if parts.is_empty() {
            "working...".to_string()
        } else {
            parts.join(" - ")
        }
    }

    /// Completion ratio in `0..=1` for progress bars.
    pub fn ratio(&self) -> f64 {
        if self.bytes_total > 0 {
            (self.bytes_done as f64 / self.bytes_total as f64).min(1.0)
        } else if self.file_total > 0 {
            (self.file_index as f64 / self.file_total as f64).min(1.0)
        } else {
            0.0
        }
    }
}

/// Final result screen content.
#[derive(Debug, Clone)]
pub struct ResultView {
    pub title: String,
    pub lines: Vec<String>,
}

/// Build the result view for a selective update report.
pub fn selective_result_view(report: &UpdateReport) -> ResultView {
    let mut lines = vec![format!(
        "Done: {} file(s) written ({}), {} deleted",
        report.files_written,
        human(report.bytes_written),
        report.files_deleted
    )];
    if !report.files_kept.is_empty() {
        lines.push(format!(
            "Kept {} file(s) for the user",
            report.files_kept.len()
        ));
    }
    if let Some(t) = &report.torrent {
        let payload = t.payload_downloaded.max(0) as u64;
        let saved_pct = if t.archive_size > 0 {
            (100.0 * (1.0 - payload as f64 / t.archive_size as f64)).max(0.0)
        } else {
            0.0
        };
        lines.push(format!(
            "Torrent transfer: {}/{} pieces requested ({} on the wire), payload downloaded {}, \
             uploaded {}; archive {} -> saved {:.1}%",
            t.pieces_requested,
            t.pieces_total,
            human(t.requested_piece_bytes),
            human(payload),
            human(t.payload_uploaded.max(0) as u64),
            human(t.archive_size),
            saved_pct
        ));
    }
    let acct = report.plan.disk_accounting;
    lines.push(format!(
        "Net disk change {} (temporary peak {})",
        human_signed(acct.net_change_bytes),
        human(acct.temporary_peak_bytes)
    ));
    ResultView {
        title: "Update complete".into(),
        lines,
    }
}

/// Build the result view for a received folder-share update.
pub fn share_result_view(report: &crate::share::ShareUpdateReport) -> ResultView {
    let mut lines = vec![format!(
        "Done: {} file(s) written ({}), {} deleted, {} skipped",
        report.files_written,
        human(report.bytes_written),
        report.files_deleted,
        report.files_skipped
    )];
    if !report.files_kept.is_empty() {
        lines.push(format!(
            "Kept {} file(s) for the user",
            report.files_kept.len()
        ));
    }
    lines.push(format!(
        "Share transfer: {}/{} pieces downloaded ({} on the wire), payload downloaded {}; \
         reused {} local piece(s)",
        report.pieces_downloaded,
        report.plan.meta.num_pieces,
        human(report.piece_bytes_downloaded),
        human(report.payload_download.max(0) as u64),
        report.plan.pieces_reused
    ));
    let acct = report.plan.disk_accounting;
    lines.push(format!(
        "Net disk change {} (temporary peak {})",
        human_signed(acct.net_change_bytes),
        human(acct.temporary_peak_bytes)
    ));
    ResultView {
        title: "Share update complete".into(),
        lines,
    }
}

/// Build the result view for a clean reinstall report.
pub fn reinstall_result_view(report: &ReinstallReport) -> ResultView {
    let mut lines = vec![format!(
        "Extracted {} entries ({}) and swapped them into place",
        report.extracted_entries,
        human(report.extracted_bytes)
    )];
    if !report.files_kept.is_empty() {
        lines.push(format!(
            "Kept {} file(s) for the user",
            report.files_kept.len()
        ));
    }
    ResultView {
        title: "Reinstall complete".into(),
        lines,
    }
}
