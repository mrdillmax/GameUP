use crate::cli::args::{ResumeArgs, ShareArgs, TargetArgs};
use crate::cli::common::{
    WorkDir, load_settings, network_limits, resolve_network, resolved_port, torrent_config,
};
use crate::cli::output::{print_share_info, share_progress};
use crate::cli::target::{reject_share_filters, share_options};
use anyhow::{Context, Result};
use gameup::flow::{self, ShareRequest, ShareSessionEvent};
use gameup::format::human;
use gameup::share::{self, ShareCode};

pub(super) fn cmd_share(args: ShareArgs) -> Result<()> {
    let settings = load_settings();
    let net = resolve_network(&args.network, &settings);
    let limits = network_limits(&net);
    let req = ShareRequest {
        folder: args.folder,
        excluded: args.exclude.into_iter().collect(),
        piece_size: args.piece_size_kib.saturating_mul(1024),
        port: resolved_port(args.port, net.listen_port, 6881),
        dht: args.dht,
        lsd: args.lsd,
        download_limit: limits.download_limit,
        upload_limit: limits.upload_limit,
        max_connections: limits.max_connections,
        peer_ip: args.peer_ip,
    };
    let prepared = flow::prepare_share(&req)?;
    if let Some(out) = &args.output {
        std::fs::write(out, &prepared.build.torrent)
            .with_context(|| format!("cannot write '{}'", out.display()))?;
        println!("Saved torrent: {}", out.display());
    }
    print_share_info(&prepared.info);
    if args.no_seed {
        println!("Not seeding (--no-seed).");
        return Ok(());
    }
    println!("Press Ctrl+C to stop.");
    let stopping = std::sync::atomic::AtomicBool::new(false);
    flow::run_share(&prepared, &req, &stopping, |event| match event {
        ShareSessionEvent::Ready(_) => {}
        ShareSessionEvent::Status(status) => {
            println!(
                "Peers connected: {} | uploaded {} | state {}",
                status.peers,
                human(status.uploaded),
                status.state
            );
        }
    })?;
    Ok(())
}

pub(super) fn receive_share_code(target: &TargetArgs) -> Result<()> {
    reject_share_filters(target)?;
    let code_text = target
        .share_code
        .as_deref()
        .context("share-code source is missing")?;
    let code = ShareCode::decode(code_text)?;
    let mut work = WorkDir::create(target)?;
    let config = torrent_config(target, &work, ResumeArgs::default())?;
    let progress = share_progress();
    share::receive_share_update(
        &code,
        config,
        &target.target_dir,
        &share_options(target),
        &progress,
    )?;
    work.finish()
}
