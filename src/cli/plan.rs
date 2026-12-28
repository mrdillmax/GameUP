use crate::cli::args::{ResumeArgs, TargetArgs};
use crate::cli::common::{WorkDir, print_resume_notice, torrent_config};
use crate::cli::output::{make_progress, print_plan, share_progress};
use crate::cli::target::{
    filter_options, reinstall_options, reject_share_filters, require_source, resolve_torrent_spec,
    selective_options, share_options, verify_expected_sha256,
};
use anyhow::Result;
use gameup::disk;
use gameup::filter::PARTIAL_WARNING;
use gameup::format::human;
use gameup::reinstall::{self, ArchiveFormat};
use gameup::share::{self, ShareCode};
use gameup::torrent::TorrentReader;
use gameup::updater;
use std::io::{Read, Seek, SeekFrom};

pub(super) fn cmd_plan(target: TargetArgs) -> Result<()> {
    require_source(&target)?;
    filter_options(&target).validate()?;
    verify_expected_sha256(&target, true)?;
    if let Some(code_text) = &target.share_code {
        reject_share_filters(&target)?;
        let code = ShareCode::decode(code_text)?;
        let work = WorkDir::create(&target)?;
        let config = torrent_config(&target, &work, ResumeArgs::default())?;
        let progress = share_progress();
        share::plan_share_update(
            &code,
            config,
            &target.target_dir,
            &share_options(&target),
            &progress,
        )?;
        return Ok(());
    }
    let progress = make_progress(true);
    if let Some(archive) = &target.archive {
        match reinstall::detect_format(archive)? {
            ArchiveFormat::Zip if !target.force_reinstall => {
                updater::plan_from_local_archive(
                    archive,
                    &target.target_dir,
                    &selective_options(&target),
                    &progress,
                )?;
            }
            _ => {
                let plan = reinstall::plan_reinstall(
                    archive,
                    &target.target_dir,
                    &reinstall_options(&target),
                )?;
                println!("Full reinstall ({}) planned:", plan.format.label());
                println!("  Reason: {}", plan.reason);
                print_plan(&plan.plan, true);
            }
        }
        return Ok(());
    }

    // Torrent target: open session, probe format, plan according to format.
    let spec = resolve_torrent_spec(&target)?;
    print_resume_notice(&spec, ResumeArgs::default());
    let work = WorkDir::create(&target)?;
    let config = torrent_config(&target, &work, ResumeArgs::default())?;
    let mut reader = TorrentReader::open(spec, config)?;
    let format = match reinstall::format_from_name(&reader.file_name) {
        Some(f) => Some(f),
        None => {
            let mut magic = [0u8; 6];
            let n = reader.read(&mut magic)?;
            reader.seek(SeekFrom::Start(0))?;
            reinstall::detect_format_magic(&magic[..n])
        }
    };
    if format == Some(ArchiveFormat::Zip) && !target.force_reinstall {
        updater::plan_from_open_torrent(
            reader,
            &target.target_dir,
            &selective_options(&target),
            &progress,
        )?;
    } else {
        let label = format.map(|f| f.label()).unwrap_or("non-ZIP");
        let archive_size = reader.total_size;
        let why = if target.force_reinstall {
            "--force-reinstall was requested"
        } else {
            "selective extraction is not possible"
        };
        println!(
            "{label} archive in torrent: {why}, so `update` will download the full archive and \
             perform a clean reinstall (old target folder removed, archive fully unpacked). Showing \
             the exact change list requires the archive; run `gameup update` (or `gameup plan \
             --archive <path>` on a downloaded copy)."
        );
        let filters = filter_options(&target);
        if filters.is_active() {
            println!("Filters: {}", filters.describe());
            println!("Warning: {PARTIAL_WARNING}");
        }
        if let Some(space) = disk::disk_space_for_path(&target.target_dir) {
            println!(
                "Disk space: {} free of {} on target filesystem; full archive is {} (unpacked size \
                 is checked during extraction).",
                human(space.available),
                human(space.total),
                human(archive_size)
            );
        }
    }
    Ok(())
}
