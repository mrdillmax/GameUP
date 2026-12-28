use crate::cli::args::{InstallArgs, UpdateArgs};
use crate::cli::common::{WorkDir, print_resume_notice, torrent_config};
use crate::cli::output::make_progress;
use crate::cli::plan::cmd_plan;
use crate::cli::share::receive_share_code;
use crate::cli::target::{
    filter_options, reinstall_options, require_source, resolve_torrent_spec, selective_options,
    verify_expected_sha256,
};
use anyhow::{Context, Result, bail};
use gameup::reinstall::{self, ArchiveFormat};
use gameup::updater;

pub(super) fn cmd_update(args: UpdateArgs) -> Result<()> {
    let UpdateArgs {
        target,
        resume,
        dry_run,
    } = args;
    require_source(&target)?;
    filter_options(&target).validate()?;
    if dry_run {
        return cmd_plan(target);
    }
    verify_expected_sha256(&target, false)?;
    if target.share_code.is_some() {
        receive_share_code(&target)?;
        return Ok(());
    }
    let progress = make_progress(true);

    if let Some(archive) = &target.archive {
        match reinstall::detect_format(archive)? {
            ArchiveFormat::Zip if !target.force_reinstall => {
                updater::selective_update_from_archive(
                    archive,
                    &target.target_dir,
                    &selective_options(&target),
                    &progress,
                )?;
            }
            _ => {
                reinstall::reinstall_archive(
                    archive,
                    &target.target_dir,
                    &reinstall_options(&target),
                    &progress,
                )?;
            }
        }
        return Ok(());
    }

    let spec = resolve_torrent_spec(&target)?;
    print_resume_notice(&spec, resume);
    let mut work = WorkDir::create(&target)?;
    let config = torrent_config(&target, &work, resume)?;
    match updater::update_from_torrent_auto(
        spec,
        config,
        &target.target_dir,
        &selective_options(&target),
        &reinstall_options(&target),
        target.force_reinstall,
        &progress,
    )? {
        updater::UpdateOutcome::Selective(report) => {
            if report.plan.changed.is_empty() && report.files_deleted == 0 {
                // Complete event already printed the summary.
            }
        }
        updater::UpdateOutcome::Reinstall(_) => {}
    }
    work.finish()?;
    Ok(())
}

pub(super) fn cmd_install(args: InstallArgs) -> Result<()> {
    let InstallArgs {
        target,
        resume,
        force,
    } = args;
    require_source(&target)?;
    filter_options(&target).validate()?;
    verify_expected_sha256(&target, false)?;
    match std::fs::metadata(&target.target_dir) {
        Ok(meta) if meta.is_dir() => {
            let non_empty = std::fs::read_dir(&target.target_dir)
                .with_context(|| format!("cannot read '{}'", target.target_dir.display()))?
                .next()
                .is_some();
            if non_empty && !force {
                bail!(
                    "target directory '{}' already exists and is not empty; pass --force to install over it",
                    target.target_dir.display()
                );
            }
        }
        Ok(_) => bail!(
            "game path '{}' exists and is not a directory",
            target.target_dir.display()
        ),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => {
            return Err(e)
                .with_context(|| format!("cannot inspect '{}'", target.target_dir.display()));
        }
    }
    if target.share_code.is_some() {
        receive_share_code(&target)?;
        return Ok(());
    }
    let progress = make_progress(true);
    if let Some(archive) = &target.archive {
        match reinstall::detect_format(archive)? {
            ArchiveFormat::Zip if !force => {
                let mut options = selective_options(&target);
                options.delete_orphans = true;
                updater::selective_update_from_archive(
                    archive,
                    &target.target_dir,
                    &options,
                    &progress,
                )?;
            }
            _ => {
                reinstall::reinstall_archive(
                    archive,
                    &target.target_dir,
                    &reinstall_options(&target),
                    &progress,
                )?;
            }
        }
        return Ok(());
    }

    let spec = resolve_torrent_spec(&target)?;
    print_resume_notice(&spec, resume);
    let mut work = WorkDir::create(&target)?;
    let config = torrent_config(&target, &work, resume)?;
    let mut selective = selective_options(&target);
    selective.delete_orphans = true;
    match updater::update_from_torrent_auto(
        spec,
        config,
        &target.target_dir,
        &selective,
        &reinstall_options(&target),
        force,
        &progress,
    )? {
        updater::UpdateOutcome::Selective(_) | updater::UpdateOutcome::Reinstall(_) => {}
    }
    work.finish()?;
    Ok(())
}
