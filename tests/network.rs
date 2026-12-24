//! Network transfer settings (SPEC C14): settings round-trip, values reaching
//! the libtorrent shim, and throttled loopback transfers.

use gameup::lt::{LtSession, NetworkLimits};
use gameup::settings::AppSettings;
use gameup::torrent::{self, Seeder, TorrentConfig, TorrentReader, TorrentSourceSpec};
use std::fs::File;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

fn temp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("gameup-network-{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn build_archive(dir: &Path, name: &str, len: usize) -> PathBuf {
    let archive = dir.join(name);
    let mut data = Vec::with_capacity(len);
    let mut x = 0x1234_5678u32;
    for _ in 0..len {
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        data.push((x & 0xFF) as u8);
    }
    let file = File::create(&archive).unwrap();
    let mut zw = zip::ZipWriter::new(file);
    let opts = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Stored);
    zw.start_file("payload.bin", opts).unwrap();
    zw.write_all(&data).unwrap();
    zw.finish().unwrap();
    archive
}

#[test]
fn network_settings_round_trip_and_legacy_defaults() {
    let dir = temp_dir("settings");
    let path = dir.join("settings.json");
    let settings = AppSettings {
        completion_prompt: true,
        download_limit_kib: 64,
        upload_limit_kib: 32,
        max_connections: 40,
        listen_port: 6_889,
    };
    settings.save(&path).unwrap();
    assert_eq!(AppSettings::load(&path).unwrap(), settings);

    // Older settings files without network fields still load with zero
    // defaults (unlimited rates, default connections, automatic port).
    let legacy = dir.join("legacy.json");
    std::fs::write(&legacy, br#"{"completion_prompt":true}"#).unwrap();
    assert_eq!(
        AppSettings::load(&legacy).unwrap(),
        AppSettings {
            completion_prompt: true,
            ..Default::default()
        }
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn settings_values_reach_the_libtorrent_shim() {
    let settings = AppSettings {
        download_limit_kib: 96,
        upload_limit_kib: 48,
        max_connections: 37,
        listen_port: 6_893,
        ..Default::default()
    };
    let limits = NetworkLimits {
        download_limit: settings.download_limit_kib * 1024,
        upload_limit: settings.upload_limit_kib * 1024,
        max_connections: settings.max_connections,
    };
    let mut session =
        LtSession::new(settings.listen_port, false, false, false, limits).unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    while !session.is_listening() && Instant::now() < deadline {
        session.tick();
        std::thread::sleep(Duration::from_millis(10));
    }
    let snapshot = session.configured_network().unwrap();
    assert_eq!(snapshot.download_limit, 96 * 1024);
    assert_eq!(snapshot.upload_limit, 48 * 1024);
    assert_eq!(snapshot.max_connections, 37);
    assert_eq!(snapshot.listen_port, 6_893);
}

fn loopback_transfer(reader_limit: u32, seeder_limit: u32) -> Duration {
    let tag = format!("limit-r{reader_limit}-s{seeder_limit}");
    let dir = temp_dir(&tag);
    let archive = build_archive(&dir, "app.zip", 48 * 1024);
    // One 64 KiB piece covers the whole 48 KiB archive so the timing reflects
    // the configured rate limit rather than per-piece scheduling overhead.
    let bytes = torrent::create_torrent_bytes(&archive, 64 * 1024).unwrap();
    let seed_port = torrent::pick_free_port().unwrap();
    let mut seeder = Seeder::start_in_with_limits(
        bytes.clone(),
        &dir,
        seed_port,
        false,
        false,
        NetworkLimits {
            upload_limit: seeder_limit,
            ..Default::default()
        },
    )
    .unwrap();
    let config = TorrentConfig {
        save_dir: dir.join("work"),
        listen_port: torrent::pick_free_port().unwrap(),
        initial_peers: vec![format!("127.0.0.1:{seed_port}")],
        enable_dht: false,
        enable_lsd: false,
        enable_upnp: false,
        timeout: Duration::from_secs(30),
        download_limit: reader_limit,
        upload_limit: 0,
        max_connections: 0,
        resume_root: None,
        discard_resume: false,
        cancel: None,
    };
    let mut reader = TorrentReader::open(TorrentSourceSpec::Bytes(bytes), config).unwrap();
    let started = Instant::now();
    let mut out = Vec::new();
    let mut buf = [0u8; 8192];
    loop {
        seeder.tick();
        let n = reader.read(&mut buf).unwrap();
        if n == 0 {
            break;
        }
        out.extend_from_slice(&buf[..n]);
    }
    let elapsed = started.elapsed();
    assert_eq!(out.len() as u64, reader.total_size);
    drop(reader);
    drop(seeder);
    let _ = std::fs::remove_dir_all(&dir);
    elapsed
}

#[test]
fn throttled_loopback_transfer_respects_reader_download_limit() {
    // ~49 KiB at 8 KiB/s needs about 6 s; unthrottled loopback finishes well
    // under 3 s.
    let elapsed = loopback_transfer(8 * 1024, 0);
    assert!(
        elapsed >= Duration::from_secs(4),
        "reader download limit should throttle loopback transfer, took {elapsed:?}"
    );
}

#[test]
fn throttled_loopback_transfer_respects_seeder_upload_limit() {
    let elapsed = loopback_transfer(0, 8 * 1024);
    assert!(
        elapsed >= Duration::from_secs(4),
        "seeder upload limit should throttle loopback transfer, took {elapsed:?}"
    );
}

#[test]
fn cli_settings_apply_and_cli_flags_override_the_configured_download_limit() {
    let dir = temp_dir("cli-settings-limit");
    let archive = build_archive(&dir, "app.zip", 48 * 1024);
    let bytes = torrent::create_torrent_bytes(&archive, 64 * 1024).unwrap();
    let torrent_path = dir.join("app.zip.torrent");
    std::fs::write(&torrent_path, &bytes).unwrap();
    let seed_port = torrent::pick_free_port().unwrap();
    let mut seeder = Seeder::start(bytes.clone(), &archive, seed_port, false).unwrap();

    let config_home = dir.join("config");
    let settings_path = config_home.join("gameup").join("settings.json");
    AppSettings {
        download_limit_kib: 12,
        ..Default::default()
    }
    .save(&settings_path)
    .unwrap();
    let bin = env!("CARGO_BIN_EXE_gameup");
    let run_update = |target: &Path, work: &Path, extra: &[&str]| {
        let mut args = vec![
            "update".to_string(),
            "--torrent".into(),
            torrent_path.to_string_lossy().into_owned(),
            "--target-dir".into(),
            target.to_string_lossy().into_owned(),
            "--peer".into(),
            format!("127.0.0.1:{seed_port}"),
            "--work-dir".into(),
            work.to_string_lossy().into_owned(),
        ];
        args.extend(extra.iter().map(|s| (*s).to_string()));
        let started = Instant::now();
        let out = Command::new(bin)
            .args(&args)
            .env("XDG_CONFIG_HOME", &config_home)
            .stdin(Stdio::null())
            .output()
            .expect("CLI update must launch");
        assert!(
            out.status.success(),
            "CLI update failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        started.elapsed()
    };

    // Settings file supplies the 12 KiB/s download limit (~4 s for 49 KiB).
    let target_settings = dir.join("target-settings");
    let elapsed_settings = run_update(&target_settings, &dir.join("work-settings"), &[]);
    seeder.tick();
    assert_eq!(
        std::fs::metadata(target_settings.join("payload.bin"))
            .unwrap()
            .len(),
        48 * 1024
    );
    assert!(
        elapsed_settings >= Duration::from_secs(3),
        "settings download limit should throttle CLI update, took {elapsed_settings:?}"
    );

    // Explicit CLI flag overrides the settings limit with unlimited transfer.
    let target_override = dir.join("target-override");
    let elapsed_override = run_update(
        &target_override,
        &dir.join("work-override"),
        &["--download-limit", "0"],
    );
    seeder.tick();
    assert_eq!(
        std::fs::metadata(target_override.join("payload.bin"))
            .unwrap()
            .len(),
        48 * 1024
    );
    assert!(
        elapsed_override < Duration::from_secs(3),
        "--download-limit 0 should override settings and avoid throttling, took {elapsed_override:?}"
    );
    drop(seeder);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn cli_help_documents_network_flags() {
    let bin = env!("CARGO_BIN_EXE_gameup");
    let out = Command::new(bin)
        .args(["update", "--help"])
        .output()
        .unwrap();
    assert!(out.status.success());
    let help = String::from_utf8_lossy(&out.stdout);
    for flag in [
        "--download-limit",
        "--upload-limit",
        "--max-connections",
        "--listen-port",
    ] {
        assert!(help.contains(flag), "update --help must list {flag}: {help}");
    }
}
