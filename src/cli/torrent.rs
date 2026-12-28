use crate::cli::args::{CreateTorrentArgs, SeedArgs};
use crate::cli::common::{load_settings, network_limits, resolve_network, resolved_port};
use anyhow::{Context, Result};
use gameup::format::human;
use gameup::torrent::{self, Seeder};
use std::time::Duration;

pub(super) fn cmd_create_torrent(args: CreateTorrentArgs) -> Result<()> {
    let bytes =
        torrent::create_torrent_bytes(&args.archive, args.piece_size_kib.saturating_mul(1024))
            .with_context(|| format!("cannot create torrent for '{}'", args.archive.display()))?;
    let out = args.output.unwrap_or_else(|| {
        let mut p = args.archive.clone();
        let name = format!(
            "{}.torrent",
            p.file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| "archive".into())
        );
        p.set_file_name(name);
        p
    });
    std::fs::write(&out, &bytes).with_context(|| format!("cannot write '{}'", out.display()))?;
    println!(
        "Created {} ({} bytes) for {}",
        out.display(),
        bytes.len(),
        args.archive.display()
    );
    Ok(())
}

pub(super) fn cmd_seed(args: SeedArgs) -> Result<()> {
    let (torrent_path, torrent_bytes) = match &args.torrent {
        Some(p) => {
            let bytes =
                std::fs::read(p).with_context(|| format!("cannot read '{}'", p.display()))?;
            (p.clone(), bytes)
        }
        None => {
            let mut p = args.archive.clone();
            let name = format!(
                "{}.torrent",
                p.file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| "archive".into())
            );
            p.set_file_name(name);
            if p.is_file() {
                let bytes =
                    std::fs::read(&p).with_context(|| format!("cannot read '{}'", p.display()))?;
                (p, bytes)
            } else {
                let bytes = torrent::create_torrent_bytes(
                    &args.archive,
                    args.piece_size_kib.saturating_mul(1024),
                )
                .with_context(|| {
                    format!("cannot create torrent for '{}'", args.archive.display())
                })?;
                std::fs::write(&p, &bytes)
                    .with_context(|| format!("cannot write '{}'", p.display()))?;
                println!("Created {}", p.display());
                (p, bytes)
            }
        }
    };

    let settings = load_settings();
    let net = resolve_network(&args.network, &settings);
    let port = resolved_port(args.port, net.listen_port, 6881);
    let mut seeder = Seeder::start_with_limits(
        torrent_bytes,
        &args.archive,
        port,
        args.dht,
        network_limits(&net),
    )?;
    println!(
        "Seeding {} (torrent {}) on TCP port {}",
        args.archive.display(),
        torrent_path.display(),
        seeder.listen_port
    );
    println!(
        "Peers can connect with: gameup update --torrent {} --peer 127.0.0.1:{} --target-dir <DIR>",
        torrent_path.display(),
        seeder.listen_port
    );
    println!("Press Ctrl+C to stop.");
    let mut last_peers: Option<i32> = None;
    loop {
        seeder.tick();
        for _ in seeder.drain_events() {}
        let st = seeder.status();
        if last_peers != Some(st.num_peers) {
            println!(
                "Peers connected: {} | uploaded {} | state {}",
                st.num_peers,
                human(st.total_payload_upload.max(0) as u64),
                st.state
            );
            last_peers = Some(st.num_peers);
        }
        std::thread::sleep(Duration::from_millis(500));
    }
}
