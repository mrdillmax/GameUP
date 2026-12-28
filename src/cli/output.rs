use gameup::diff::ChangeReason;
use gameup::filter::PARTIAL_WARNING;
use gameup::format::{human, human_signed};
use gameup::share::{self, ShareEvent, ShareInfo, ShareProgress, ShareUpdateReport};
use gameup::updater::{PlanSummary, Progress, UpdateEvent, UpdateReport};
use gameup::verify::VerificationReport;

pub(super) fn share_progress() -> ShareProgress {
    ShareProgress::new(print_share_event)
}

pub(super) fn print_verification(report: &VerificationReport) {
    if report.is_clean() {
        println!(
            "OK: {} file(s) verified, target is clean.",
            report.checked_files
        );
        return;
    }
    println!(
        "Verification found {} problem(s) in {} checked file(s):",
        report.problem_count(),
        report.checked_files
    );
    for problem in &report.problems {
        println!(
            "  {:<7} {} ({})",
            problem.label(),
            problem.path().display(),
            problem.detail()
        );
    }
}

pub(super) fn print_share_info(info: &ShareInfo) {
    println!("Share name: {}", info.name);
    println!("Share code: {}", info.code);
    println!("Info-hash: {}", info.info_hash);
    println!("Peer address: {}", info.peer);
    println!("SHA-256 fingerprint: {}", info.sha256);
    println!(
        "Content: {} file(s), {} ({} pieces x {})",
        info.files,
        human(info.total_size),
        info.num_pieces,
        human(info.piece_length)
    );
}

fn print_share_event(event: &ShareEvent) {
    match event {
        ShareEvent::Metadata {
            name,
            info_hash,
            sha256,
            files,
            total_size,
            piece_length,
            num_pieces,
        } => {
            println!("Share: {name}");
            println!("Info-hash: {info_hash}");
            println!("SHA-256 fingerprint: {sha256}");
            println!(
                "Content: {files} file(s), {} ({} pieces x {})",
                human(*total_size),
                num_pieces,
                human(*piece_length)
            );
        }
        ShareEvent::Plan(plan) => print_share_plan(plan),
        ShareEvent::DeletionWarning { files } => {
            println!(
                "Warning: {} local file(s) absent from the share will be deleted unless kept:",
                files.len()
            );
            for path in files {
                println!("  ! {}", path.display());
            }
        }
        ShareEvent::FileStarted {
            index,
            total,
            path,
            size,
        } => println!(
            "  [{}/{}] writing {} ({})",
            index + 1,
            total,
            path.display(),
            human(*size)
        ),
        ShareEvent::FileFinished {
            index, total, path, ..
        } => {
            println!("  [{}/{}] ok {}", index + 1, total, path.display())
        }
        ShareEvent::FileDeleted { path } => println!("  deleted {}", path.display()),
        ShareEvent::FileKept { path } => println!("  kept {}", path.display()),
        ShareEvent::Complete(report) => print_share_report(report),
    }
}

fn print_share_plan(plan: &share::SharePlan) {
    let deleted = plan.delete_list.files.len();
    println!(
        "Plan: {} file(s) to write, {} deleted, {} unchanged (share: {} file(s), {})",
        plan.changed.len(),
        deleted,
        plan.unchanged_count,
        plan.meta.files.len(),
        human(plan.meta.total_size)
    );
    for change in &plan.changed {
        let tag = match change.reason {
            share::ShareChangeReason::Missing => "NEW",
            _ => "MODIFIED",
        };
        println!(
            "  {tag:<9} {} ({})",
            change.path.display(),
            human(change.size)
        );
    }
    for path in &plan.delete_list.files {
        println!("  {:<9} {}", "DELETED", path.display());
    }
    if !plan.pieces_needed.is_empty() || plan.pieces_reused > 0 {
        println!(
            "Selective transfer: {} piece(s) to download ({}), {} local piece(s) reused.",
            plan.pieces_needed.len(),
            human(plan.bytes_to_download),
            plan.pieces_reused
        );
    }
    let acct = plan.disk_accounting;
    println!(
        "Disk impact: net permanent change {}; temporary peak {} (low-space non-atomic peak {}).",
        human_signed(acct.net_change_bytes),
        human(acct.temporary_peak_bytes),
        human(acct.low_space_peak_bytes),
    );
    if let (Some(free), Some(total)) = (plan.free_disk_bytes, plan.disk_total_bytes) {
        let needed = plan.required_disk_bytes;
        let status = if free >= needed {
            format!("enough, {} would remain free", human(free - needed))
        } else {
            format!("NOT ENOUGH, short by {}", human(needed - free))
        };
        println!(
            "Disk space: {} free of {} on target filesystem; needs {} peak for this plan ({status}).",
            human(free),
            human(total),
            human(needed)
        );
    }
    if plan.history_enabled {
        println!(
            "Rollback history: {} would be stored before writing (on target filesystem where applicable).",
            human(plan.history_bytes)
        );
    }
}

fn print_share_report(report: &ShareUpdateReport) {
    println!(
        "Done: {} file(s) written ({}), {} deleted, {} skipped; {} piece(s) downloaded ({} on the wire), payload downloaded {}; {} local piece(s) reused.",
        report.files_written,
        human(report.bytes_written),
        report.files_deleted,
        report.files_skipped,
        report.pieces_downloaded,
        human(report.piece_bytes_downloaded),
        human(report.payload_download.max(0) as u64),
        report.plan.pieces_reused
    );
    if !report.files_kept.is_empty() {
        println!("Kept {} file(s).", report.files_kept.len());
    }
}

pub(super) fn make_progress(orphans_checked: bool) -> Progress {
    Progress::new(move |event| print_event(event, orphans_checked))
}

fn print_event(event: &UpdateEvent, orphans_checked: bool) {
    match event {
        UpdateEvent::ParsingArchive => {
            println!("Reading archive tail / central directory...");
        }
        UpdateEvent::TorrentMetadata {
            archive_size,
            piece_length,
            pieces_total,
        } => {
            println!(
                "Torrent: archive {}, {} pieces x {} ({} total)",
                human(*archive_size),
                pieces_total,
                human(*piece_length),
                human(piece_length * (*pieces_total as u64))
            );
        }
        UpdateEvent::Plan(plan) => {
            print_plan(plan, orphans_checked);
        }
        UpdateEvent::DeletionWarning { files } => {
            println!(
                "Warning: {} local file(s) absent from the archive will be deleted unless kept:",
                files.len()
            );
            for path in files {
                println!("  ! {}", path.display());
            }
        }
        UpdateEvent::FileStarted {
            index,
            total,
            path,
            compressed_size,
            uncompressed_size,
        } => {
            println!(
                "  [{}/{}] extracting {} ({} compressed -> {})",
                index + 1,
                total,
                path.display(),
                human(*compressed_size),
                human(*uncompressed_size)
            );
        }
        UpdateEvent::FileFinished {
            index,
            total,
            path,
            uncompressed_size,
        } => {
            println!(
                "  [{}/{}] ok {} ({})",
                index + 1,
                total,
                path.display(),
                human(*uncompressed_size)
            );
        }
        UpdateEvent::FileDeleted { path } => {
            println!("  deleted {}", path.display());
        }
        UpdateEvent::FileKept { path } => {
            println!("  kept {}", path.display());
        }
        UpdateEvent::ReinstallDownload {
            archive_size,
            format,
        } => {
            println!(
                "{format} archive in torrent: downloading the full archive ({}) for a clean \
                 reinstall (selective update skipped)...",
                human(*archive_size)
            );
        }
        UpdateEvent::ReinstallPlanned {
            plan,
            format,
            reason,
        } => {
            println!("Full reinstall ({format}): {reason}");
            print_plan(plan, true);
        }
        UpdateEvent::ExtractStarted {
            total_entries,
            total_bytes,
        } => {
            println!(
                "Extracting full archive into a staging folder ({total_entries} entries, {})...",
                human(*total_bytes)
            );
        }
        UpdateEvent::ReinstallComplete {
            extracted_entries,
            total_bytes,
        } => {
            println!(
                "Extracted {extracted_entries} entries ({}) and swapped them into place.",
                human(*total_bytes)
            );
        }
        UpdateEvent::Complete(report) => {
            print_report(report);
        }
    }
}

pub(super) fn print_plan(plan: &PlanSummary, orphans_checked: bool) {
    if let Some(sha256) = &plan.archive_sha256 {
        println!("SHA-256 fingerprint: {sha256}");
    }
    if plan.filters.is_active() {
        println!("Filters: {}", plan.filters.describe());
        println!("Warning: {PARTIAL_WARNING}");
    }
    if let Some(prefix) = &plan.detected_prefix {
        println!("Detected archive prefix: {prefix}");
    }
    let new = plan.new_files();
    let modified = plan.modified_files();
    let deleted = plan.delete_files.len();
    println!(
        "Plan: {} new, {} modified, {} deleted, {} unchanged (archive: {} entries, {})",
        new,
        modified,
        deleted,
        plan.unchanged_count,
        plan.total_archive_entries,
        human(plan.archive_size)
    );
    for change in &plan.changed {
        match change.reason {
            ChangeReason::Missing => {
                println!(
                    "  {:<9} {} ({})",
                    "NEW",
                    change.path.display(),
                    human(change.uncompressed_size)
                );
            }
            ChangeReason::SizeMismatch { local_size } => {
                println!(
                    "  {:<9} {} (size {} -> {}, crc {:08x})",
                    "MODIFIED",
                    change.path.display(),
                    human(local_size),
                    human(change.uncompressed_size),
                    change.crc32
                );
            }
            ChangeReason::CrcMismatch { local_crc32 } => {
                println!(
                    "  {:<9} {} (crc {:08x} -> {:08x}, {})",
                    "MODIFIED",
                    change.path.display(),
                    local_crc32,
                    change.crc32,
                    human(change.uncompressed_size)
                );
            }
        }
    }
    for path in &plan.delete_files {
        println!("  {:<9} {}", "DELETED", path.display());
    }
    if plan.changed.is_empty() && deleted == 0 {
        println!("No changes: the installation already matches the archive.");
    } else if plan.changed.is_empty() {
        println!("No files to download; only orphaned files would be deleted.");
    } else {
        println!(
            "Files to write: {} ({} uncompressed, {} compressed in archive).",
            plan.changed.len(),
            human(plan.changed_uncompressed_bytes),
            human(plan.changed_compressed_bytes)
        );
    }
    let acct = plan.disk_accounting;
    println!(
        "Disk impact: net permanent change {}; temporary peak {} (low-space non-atomic peak {}).",
        human_signed(acct.net_change_bytes),
        human(acct.temporary_peak_bytes),
        human(acct.low_space_peak_bytes),
    );
    if let (Some(free), Some(total)) = (plan.free_disk_bytes, plan.disk_total_bytes) {
        let needed = plan.required_disk_bytes;
        let status = if free >= needed {
            format!("enough, {} would remain free", human(free - needed))
        } else {
            format!("NOT ENOUGH, short by {}", human(needed - free))
        };
        println!(
            "Disk space: {} free of {} on target filesystem; needs {} peak for this plan ({status}).",
            human(free),
            human(total),
            human(needed)
        );
    }
    if plan.history_enabled {
        println!(
            "Rollback history: {} would be stored before writing (on target filesystem where applicable).",
            human(plan.history_bytes)
        );
    }
    if !orphans_checked {
        println!("(Orphan detection is off.)");
    }
}

fn print_report(report: &UpdateReport) {
    if let Some(t) = &report.torrent {
        let payload = t.payload_downloaded.max(0) as u64;
        let saved_pct = if t.archive_size > 0 {
            (100.0 * (1.0 - payload as f64 / t.archive_size as f64)).max(0.0)
        } else {
            0.0
        };
        println!(
            "Torrent transfer: {}/{} pieces requested ({} on the wire), payload downloaded {}, \
             uploaded {}; archive {} -> saved {:.1}%",
            t.pieces_requested,
            t.pieces_total,
            human(t.requested_piece_bytes),
            human(payload),
            human(t.payload_uploaded.max(0) as u64),
            human(t.archive_size),
            saved_pct
        );
    }
    let acct = report.plan.disk_accounting;
    println!(
        "Done: {} file(s) written ({}), {} deleted; net disk change {} (temporary peak {}).",
        report.files_written,
        human(report.bytes_written),
        report.files_deleted,
        human_signed(acct.net_change_bytes),
        human(acct.temporary_peak_bytes),
    );
}
