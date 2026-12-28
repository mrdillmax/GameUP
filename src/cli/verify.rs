use crate::cli::args::{ResumeArgs, TargetArgs, VerifyArgs};
use crate::cli::common::{WorkDir, torrent_config};
use crate::cli::output::{make_progress, print_verification, share_progress};
use crate::cli::target::{
    filter_options, reinstall_options, reject_share_filters, require_source, resolve_torrent_spec,
    selective_options, share_options, verify_expected_sha256,
};
use anyhow::{Result, bail};
use gameup::share::{ShareCode, ShareProgress};
use gameup::updater::Progress;
use gameup::verify::{self, VerificationReport};

pub(super) fn cmd_verify(args: VerifyArgs) -> Result<()> {
    let target = args.target;
    require_source(&target)?;
    let report = verify_target(&target)?;
    print_verification(&report);
    if args.repair && !report.is_clean() {
        println!(
            "Repairing {} file(s) through the update pipeline...",
            report.problem_count()
        );
        repair_target(&target)?;
        let after = verify_target(&target)?;
        print_verification(&after);
        if !after.is_clean() {
            bail!(
                "verification still reports {} problem(s) after repair",
                after.problem_count()
            );
        }
    }
    Ok(())
}

fn verify_target(target: &TargetArgs) -> Result<VerificationReport> {
    filter_options(target).validate()?;
    verify_expected_sha256(target, false)?;
    if let Some(code_text) = &target.share_code {
        reject_share_filters(target)?;
        let code = ShareCode::decode(code_text)?;
        let work = WorkDir::create(target)?;
        let config = torrent_config(target, &work, ResumeArgs::default())?;
        let report = verify::verify_share_code(
            &code,
            config,
            &target.target_dir,
            &share_options(target),
            &ShareProgress::silent(),
        )?;
        return Ok(report);
    }
    let progress = Progress::silent();
    if let Some(archive) = &target.archive {
        return Ok(verify::verify_local_archive(
            archive,
            &target.target_dir,
            &selective_options(target),
            &reinstall_options(target),
            &progress,
        )?);
    }
    let spec = resolve_torrent_spec(target)?;
    let work = WorkDir::create(target)?;
    let config = torrent_config(target, &work, ResumeArgs::default())?;
    Ok(verify::verify_torrent(
        spec,
        config,
        &target.target_dir,
        &selective_options(target),
        &reinstall_options(target),
        &progress,
    )?)
}

fn repair_target(target: &TargetArgs) -> Result<()> {
    if let Some(code_text) = &target.share_code {
        let code = ShareCode::decode(code_text)?;
        let mut work = WorkDir::create(target)?;
        let config = torrent_config(target, &work, ResumeArgs::default())?;
        let progress = share_progress();
        verify::repair_share_code(
            &code,
            config,
            &target.target_dir,
            &share_options(target),
            &progress,
        )?;
        work.finish()?;
        return Ok(());
    }
    let progress = make_progress(false);
    if let Some(archive) = &target.archive {
        verify::repair_local_archive(
            archive,
            &target.target_dir,
            &selective_options(target),
            &reinstall_options(target),
            &progress,
        )?;
        return Ok(());
    }
    let spec = resolve_torrent_spec(target)?;
    let mut work = WorkDir::create(target)?;
    let config = torrent_config(target, &work, ResumeArgs::default())?;
    verify::repair_torrent(
        spec,
        config,
        &target.target_dir,
        &selective_options(target),
        &reinstall_options(target),
        &progress,
    )?;
    work.finish()?;
    Ok(())
}
