use gameup::diff::ChangeReason;
use gameup::reinstall::{self, ReinstallOptions};
use gameup::torrent::{self, Seeder, TorrentConfig, TorrentSourceSpec};
use gameup::updater::{self, Progress, SelectiveOptions, UpdateEvent};
use gameup::ziparch::{self, ZipArchive};
use std::fs;
use std::fs::File;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[test]
fn front_ends_use_library_core_without_cli_subprocesses() {
    let main_source = include_str!("../src/main.rs");
    assert!(!main_source.contains("std::process::Command"));
    assert!(!main_source.contains("Command::new"));
    assert!(main_source.contains("gameup::updater"));
}

#[test]
fn settings_round_trip_and_default_have_no_persistent_artifacts() {
    use gameup::settings::{AppSettings, SettingsError};

    let dir = temp_dir("settings-round-trip");
    let path = dir.join("settings.json");

    let missing = AppSettings::load_optional(&path).unwrap();
    assert_eq!(missing, AppSettings::default());
    assert!(!path.exists());

    let settings = AppSettings {
        completion_prompt: true,
        ..Default::default()
    };
    settings.save(&path).unwrap();

    let loaded = AppSettings::load(&path).unwrap();
    assert_eq!(loaded, settings);

    let bad = dir.join("bad.json");
    std::fs::write(&bad, b"not json").unwrap();
    assert!(matches!(
        AppSettings::load(&bad),
        Err(SettingsError::Json(_))
    ));

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn temporary_guard_and_completion_choices_cover_default_and_deferred_cleanup() {
    use gameup::lifecycle::{CompletionChoice, CompletionPrompt, TemporaryGuard};

    let dir = temp_dir("temporary-cleanup");
    let work = dir.join("work");
    std::fs::create_dir_all(&work).unwrap();
    std::fs::write(work.join("piece.bin"), b"piece").unwrap();

    {
        let mut guard = TemporaryGuard::new(work.clone()).unwrap();
        assert!(work.exists());
        let bytes = guard.cleanup_now().unwrap();
        assert_eq!(bytes, 5);
    }
    assert!(!work.exists());

    std::fs::create_dir_all(&work).unwrap();
    std::fs::write(work.join("piece.bin"), b"piece").unwrap();
    {
        let _guard = TemporaryGuard::new(work.clone()).unwrap();
        assert!(work.exists());
    }
    assert!(
        !work.exists(),
        "dropping the guard removes default work data"
    );

    let prompt = CompletionPrompt::new(false);
    assert_eq!(
        prompt.choice_for_completion(CompletionChoice::CleanLater),
        None
    );

    let prompt = CompletionPrompt::new(true);
    assert_eq!(
        prompt.choice_for_completion(CompletionChoice::CleanNow),
        Some(CompletionChoice::CleanNow)
    );
    assert_eq!(
        prompt.choice_for_completion(CompletionChoice::Defer),
        Some(CompletionChoice::Defer)
    );

    let _ = std::fs::remove_dir_all(&dir);
}

fn temp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("gameup-integration-{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn deferred_cleanup_removes_only_declared_items_and_reports_size() {
    use gameup::lifecycle::{CleanupReport, DeferredCleanup};

    let dir = temp_dir("deferred-cleanup");
    let work = dir.join("work");
    let keep = dir.join("keep.txt");
    std::fs::create_dir_all(&work).unwrap();
    std::fs::write(work.join("piece.bin"), b"piece-data").unwrap();
    std::fs::write(work.join("resume.bin"), b"resume").unwrap();
    std::fs::write(&keep, b"must survive").unwrap();

    let mut cleanup = DeferredCleanup::default();
    cleanup.register(work.clone());

    let registry_path = dir.join("deferred-cleanup.json");
    cleanup.save(&registry_path).unwrap();
    let mut cleanup = DeferredCleanup::load_optional(&registry_path).unwrap();

    let report = cleanup.cleanup().unwrap();
    assert_eq!(
        report,
        CleanupReport {
            removed_items: vec![work.clone()],
            bytes_freed: 16,
        }
    );
    assert!(!work.exists());
    assert_eq!(std::fs::read(&keep).unwrap(), b"must survive");

    let _ = std::fs::remove_dir_all(&dir);
}

fn pseudo_random(len: usize, seed: u32) -> Vec<u8> {
    let mut x = seed.wrapping_mul(2654435761).max(1);
    let mut out = Vec::with_capacity(len);
    for _ in 0..len {
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        out.push((x & 0xFF) as u8);
    }
    out
}

fn build_zip(path: &Path, files: &[(&str, &[u8])]) {
    let file = File::create(path).unwrap();
    let mut zw = zip::ZipWriter::new(file);
    for (name, data) in files {
        let opts = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated);
        zw.start_file(*name, opts).unwrap();
        zw.write_all(data).unwrap();
    }
    zw.finish().unwrap();
}

fn write_file(root: &Path, rel: &str, data: &[u8]) {
    let path = root.join(rel);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).unwrap();
    }
    std::fs::write(path, data).unwrap();
}

fn collect_events() -> (Progress, Arc<Mutex<Vec<UpdateEvent>>>) {
    let events: Arc<Mutex<Vec<UpdateEvent>>> = Arc::new(Mutex::new(Vec::new()));
    let events_clone = events.clone();
    let progress = Progress::new(move |ev| {
        events_clone.lock().unwrap().push(ev.clone());
    });
    (progress, events)
}

#[test]
fn local_zip_plan_auto_detects_single_root_prefix() {
    let dir = temp_dir("auto-prefix");
    let zip_path = dir.join("app.zip");
    let game_dir = dir.join("installed");
    std::fs::create_dir_all(&game_dir).unwrap();

    build_zip(
        &zip_path,
        &[("App/a.txt", b"alpha"), ("App/sub/b.txt", b"beta")],
    );

    let result = updater::plan_from_local_archive(
        &zip_path,
        &game_dir,
        &SelectiveOptions::default(),
        &Progress::silent(),
    )
    .unwrap();

    assert_eq!(result.plan.detected_prefix.as_deref(), Some("App/"));
    assert_eq!(result.plan.changed.len(), 2);
    assert_eq!(result.plan.changed[0].path, PathBuf::from("a.txt"));
    assert_eq!(result.plan.changed[1].path, PathBuf::from("sub/b.txt"));

    let report = updater::selective_update_from_archive(
        &zip_path,
        &game_dir,
        &SelectiveOptions {
            deletion: gameup::diff::DeletionOptions {
                confirm_delete: true,
                ..Default::default()
            },
            ..Default::default()
        },
        &Progress::silent(),
    )
    .unwrap();
    assert_eq!(report.files_written, 2);
    assert_eq!(std::fs::read(game_dir.join("a.txt")).unwrap(), b"alpha");
    assert_eq!(std::fs::read(game_dir.join("sub/b.txt")).unwrap(), b"beta");

    build_zip(
        &zip_path,
        &[("App/a.txt", b"alpha-v2"), ("App/sub/b.txt", b"beta-v2")],
    );
    let updated = updater::selective_update_from_archive(
        &zip_path,
        &game_dir,
        &SelectiveOptions {
            deletion: gameup::diff::DeletionOptions {
                confirm_delete: true,
                ..Default::default()
            },
            ..Default::default()
        },
        &Progress::silent(),
    )
    .unwrap();
    assert_eq!(updated.files_written, 2);
    assert_eq!(std::fs::read(game_dir.join("a.txt")).unwrap(), b"alpha-v2");
    assert_eq!(
        std::fs::read(game_dir.join("sub/b.txt")).unwrap(),
        b"beta-v2"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn local_selective_update_only_touches_changed_files() {
    let dir = temp_dir("local-update");
    let zip_path = dir.join("game.zip");
    let game_dir = dir.join("installed");
    std::fs::create_dir_all(&game_dir).unwrap();

    let unchanged = pseudo_random(120_000, 1);
    let modified_new = b"new modified content ".repeat(400);
    let new_file = pseudo_random(60_000, 2);
    let deep = b"deep new file".repeat(50);
    let root_readme = b"this root-level file is outside the prefix and must be ignored";

    build_zip(
        &zip_path,
        &[
            ("Game/unchanged.bin", &unchanged),
            ("Game/modified.txt", &modified_new),
            ("Game/new.bin", &new_file),
            ("Game/sub/deep.txt", &deep),
            ("Readme.url", root_readme),
        ],
    );

    write_file(&game_dir, "unchanged.bin", &unchanged);
    write_file(&game_dir, "modified.txt", b"old");
    // new.bin and sub/deep.txt are missing
    write_file(&game_dir, "orphan.txt", b"stale");
    write_file(&game_dir, "old/stale.dat", b"stale deep");

    let (progress, events) = collect_events();
    let report = updater::selective_update_from_archive(
        &zip_path,
        &game_dir,
        &SelectiveOptions {
            include_prefix: Some("Game/".into()),
            delete_orphans: true,
            deletion: gameup::diff::DeletionOptions {
                confirm_delete: true,
                ..Default::default()
            },
            ..Default::default()
        },
        &progress,
    )
    .unwrap();

    let changed: Vec<_> = report
        .plan
        .changed
        .iter()
        .map(|c| (c.path.clone(), c.reason))
        .collect();
    assert_eq!(changed.len(), 3, "got {changed:?}");
    assert_eq!(changed[0].0, PathBuf::from("modified.txt"));
    assert!(matches!(changed[0].1, ChangeReason::SizeMismatch { .. }));
    assert_eq!(changed[1].0, PathBuf::from("new.bin"));
    assert_eq!(changed[1].1, ChangeReason::Missing);
    assert_eq!(changed[2].0, PathBuf::from("sub/deep.txt"));
    assert_eq!(changed[2].1, ChangeReason::Missing);
    assert_eq!(report.plan.unchanged_count, 1);
    assert_eq!(report.files_written, 3);
    assert_eq!(report.files_deleted, 2);

    // Final directory matches the archive content under the prefix.
    assert_eq!(
        std::fs::read(game_dir.join("unchanged.bin")).unwrap(),
        unchanged
    );
    assert_eq!(
        std::fs::read(game_dir.join("modified.txt")).unwrap(),
        modified_new
    );
    assert_eq!(std::fs::read(game_dir.join("new.bin")).unwrap(), new_file);
    assert_eq!(std::fs::read(game_dir.join("sub/deep.txt")).unwrap(), deep);
    assert!(!game_dir.join("orphan.txt").exists());
    assert!(!game_dir.join("old/stale.dat").exists());
    assert!(
        !game_dir.join("old").exists(),
        "empty orphan dirs are pruned"
    );
    assert!(!game_dir.join("Readme.url").exists(), "outside prefix");
    // No temp files left behind.
    for entry in walk(&game_dir) {
        assert!(
            !entry.to_string_lossy().contains(".gameup.tmp"),
            "leftover temp file {}",
            entry.display()
        );
    }

    // Events were emitted for UI consumers.
    let events = events.lock().unwrap();
    let has_plan = events
        .iter()
        .any(|e| matches!(e, UpdateEvent::Plan(p) if p.changed.len() == 3));
    let has_complete = events.iter().any(|e| matches!(e, UpdateEvent::Complete(_)));
    let file_events = events
        .iter()
        .filter(|e| matches!(e, UpdateEvent::FileFinished { .. }))
        .count();
    assert!(has_plan && has_complete);
    assert_eq!(file_events, 3);

    // Second run: idempotent, nothing to do.
    let report2 = updater::selective_update_from_archive(
        &zip_path,
        &game_dir,
        &SelectiveOptions {
            include_prefix: Some("Game/".into()),
            delete_orphans: true,
            ..Default::default()
        },
        &Progress::silent(),
    )
    .unwrap();
    assert!(report2.plan.changed.is_empty());
    assert_eq!(report2.files_written, 0);
    assert_eq!(report2.files_deleted, 0);

    let _ = std::fs::remove_dir_all(&dir);
}

fn walk(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    fn rec(dir: &Path, out: &mut Vec<PathBuf>) {
        if let Ok(rd) = std::fs::read_dir(dir) {
            for item in rd.flatten() {
                let p = item.path();
                if p.is_dir() {
                    rec(&p, out);
                } else {
                    out.push(p);
                }
            }
        }
    }
    rec(dir, &mut out);
    out
}

#[test]
fn crc_mismatch_does_not_overwrite_existing_file() {
    let dir = temp_dir("atomic");
    let zip_path = dir.join("game.zip");
    let content = b"correct archive content".repeat(100);
    build_zip(&zip_path, &[("a.bin", &content)]);
    let game_dir = dir.join("installed");
    std::fs::create_dir_all(&game_dir).unwrap();
    let old = b"precious local data that must survive a failed update";
    write_file(&game_dir, "a.bin", old);

    let mut file = File::open(&zip_path).unwrap();
    let len = file.metadata().unwrap().len();
    let archive = ZipArchive::parse_tail(&mut file, len).unwrap();
    let mut entry = archive.entries[0].clone();
    ziparch::resolve_local_header(&mut file, &mut entry, len).unwrap();
    // Simulate corruption: flip the expected CRC32.
    entry.crc32 ^= 0xFFFF_FFFF;

    let target = game_dir.join("a.bin");
    let err =
        updater::write_entry_atomic(&mut file, &entry, &target, Path::new("a.bin")).unwrap_err();
    assert!(err.to_string().contains("CRC32 mismatch"), "{err}");
    assert_eq!(std::fs::read(&target).unwrap(), old, "old file untouched");
    let leftovers: Vec<_> = std::fs::read_dir(&game_dir)
        .unwrap()
        .flatten()
        .map(|e| e.file_name())
        .filter(|n| n.to_string_lossy().contains(".gameup.tmp"))
        .collect();
    assert!(leftovers.is_empty(), "temp file removed: {leftovers:?}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn torrent_selective_update_transfers_fewer_bytes_than_archive() {
    let dir = temp_dir("torrent-update");
    let archive_path = dir.join("game.zip");
    let game_dir = dir.join("installed");
    std::fs::create_dir_all(&game_dir).unwrap();

    // Unchanged data dominates the archive; only two entries changed.
    let unchanged = pseudo_random(800_000, 11);
    let unchanged_text = b"configuration that stays the same".repeat(100);
    let modified_new = pseudo_random(120_000, 12);
    let new_file = pseudo_random(80_000, 13);
    build_zip(
        &archive_path,
        &[
            ("Game/unchanged.bin", &unchanged),
            ("Game/keep.txt", &unchanged_text),
            ("Game/modified.bin", &modified_new),
            ("Game/new.bin", &new_file),
        ],
    );
    let archive_size = std::fs::metadata(&archive_path).unwrap().len();

    write_file(&game_dir, "unchanged.bin", &unchanged);
    write_file(&game_dir, "keep.txt", &unchanged_text);
    write_file(&game_dir, "modified.bin", &pseudo_random(120_000, 99));
    write_file(&game_dir, "orphan.txt", b"delete me during update");

    // --- Seed the archive from a local session ----------------------------
    let piece_size = 32 * 1024;
    let torrent_bytes = torrent::create_torrent_bytes(&archive_path, piece_size).unwrap();
    assert!(!torrent_bytes.is_empty());

    let seed_port = torrent::pick_free_port().unwrap();
    let mut leech_port = torrent::pick_free_port().unwrap();
    while leech_port == seed_port {
        leech_port = torrent::pick_free_port().unwrap();
    }
    let mut seeder = Seeder::start(torrent_bytes.clone(), &archive_path, seed_port, false).unwrap();

    // --- Selective leech through the torrent ------------------------------
    let leech_dir = dir.join("leech-work");
    let config = TorrentConfig {
        save_dir: leech_dir.clone(),
        listen_port: leech_port,
        initial_peers: vec![format!("127.0.0.1:{seed_port}")],
        enable_dht: false,
        enable_lsd: false,
        enable_upnp: false,
        timeout: Duration::from_secs(60),
        ..TorrentConfig::default()
    };
    let (progress, events) = collect_events();
    let report = updater::selective_update_from_torrent(
        TorrentSourceSpec::Bytes(torrent_bytes),
        config,
        &game_dir,
        &SelectiveOptions {
            include_prefix: Some("Game/".into()),
            delete_orphans: true,
            deletion: gameup::diff::DeletionOptions {
                confirm_delete: true,
                ..Default::default()
            },
            ..Default::default()
        },
        &progress,
    )
    .unwrap();
    seeder.tick();

    // Final directory matches the archive contents (CRC verified per file).
    assert_eq!(
        std::fs::read(game_dir.join("unchanged.bin")).unwrap(),
        unchanged
    );
    assert_eq!(
        std::fs::read(game_dir.join("keep.txt")).unwrap(),
        unchanged_text
    );
    assert_eq!(
        std::fs::read(game_dir.join("modified.bin")).unwrap(),
        modified_new
    );
    assert_eq!(std::fs::read(game_dir.join("new.bin")).unwrap(), new_file);
    assert!(!game_dir.join("orphan.txt").exists());
    let archive = ZipArchive::open(&archive_path).unwrap();
    let mut file = File::open(&archive_path).unwrap();
    for entry in &archive.entries {
        let rel = entry.filename.strip_prefix("Game/").unwrap();
        let local = game_dir.join(rel);
        let (crc, size) = gameup::diff::file_crc32(&local).unwrap();
        assert_eq!(size, entry.uncompressed_size);
        assert_eq!(crc, entry.crc32, "final CRC mismatch for {rel}");
        let data = ziparch::extract_entry(&mut file, entry).unwrap();
        assert_eq!(std::fs::read(&local).unwrap(), data);
    }

    // Strictly fewer bytes than the full archive.
    let transfer = report.torrent.as_ref().expect("torrent transfer stats");
    assert_eq!(report.plan.changed.len(), 2, "only modified + new");
    assert_eq!(report.plan.unchanged_count, 2);
    assert_eq!(report.files_written, 2);
    assert_eq!(report.files_deleted, 1);
    let downloaded = transfer.payload_downloaded.max(0) as u64;
    assert!(
        downloaded > 0,
        "expected some payload downloaded, got {downloaded}"
    );
    assert!(
        downloaded < archive_size,
        "selective transfer ({downloaded}) must be smaller than full archive ({archive_size})"
    );
    assert!(
        downloaded < archive_size * 3 / 4,
        "expected big savings: downloaded {downloaded} of {archive_size}"
    );
    assert!(
        transfer.pieces_requested < transfer.pieces_total,
        "only some pieces should be requested: {} of {}",
        transfer.pieces_requested,
        transfer.pieces_total
    );
    assert!(
        transfer.requested_piece_bytes < archive_size,
        "requested piece bytes {} < archive {}",
        transfer.requested_piece_bytes,
        archive_size
    );

    let events = events.lock().unwrap();
    assert!(
        events
            .iter()
            .any(|e| matches!(e, UpdateEvent::TorrentMetadata { .. }))
    );
    assert!(events.iter().any(|e| matches!(e, UpdateEvent::Plan(_))));
    assert!(events.iter().any(|e| matches!(e, UpdateEvent::Complete(_))));

    drop(seeder);
    let _ = std::fs::remove_dir_all(&dir);
}

fn seven_zip_tool() -> std::ffi::OsString {
    std::env::var_os("GAMEUP_7Z").unwrap_or_else(|| "7z".into())
}

fn rar_available() -> bool {
    Command::new("rar").output().is_ok()
}

#[test]
fn rar_auto_prefix_applies_single_root_layout() {
    if !seven_zip_available() || !rar_available() {
        eprintln!("skipping: 7z or rar not available");
        return;
    }

    let dir = temp_dir("reinstall-rar-auto-prefix");
    let src = dir.join("src");
    write_file(&src, "App/bin/app.txt", b"rar application payload");

    let archive_path = dir.join("app.rar");
    let status = Command::new("rar")
        .args(["a", "-idq"])
        .arg(&archive_path)
        .arg("App")
        .current_dir(&src)
        .status()
        .unwrap();
    assert!(status.success(), "failed to create RAR test archive");

    let target_dir = dir.join("installed");
    let options = ReinstallOptions {
        include_prefix: None,
        deletion: gameup::diff::DeletionOptions {
            confirm_delete: true,
            ..Default::default()
        },
        ..Default::default()
    };
    let plan = reinstall::plan_reinstall(&archive_path, &target_dir, &options).unwrap();
    assert_eq!(plan.plan.detected_prefix.as_deref(), Some("App/"));

    let (progress, _) = collect_events();
    reinstall::reinstall_archive(&archive_path, &target_dir, &options, &progress).unwrap();
    assert_eq!(
        std::fs::read(target_dir.join("bin/app.txt")).unwrap(),
        b"rar application payload"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn rar_archive_falls_back_to_clean_full_reinstall() {
    if !seven_zip_available() || !rar_available() {
        eprintln!("skipping: 7z or rar not available");
        return;
    }
    let dir = temp_dir("reinstall-rar");
    let src = dir.join("src");
    std::fs::create_dir_all(src.join("Crime Simulator/sub")).unwrap();
    let new_a = b"new version of a in rar".repeat(40);
    let same = b"identical content that stays unchanged".repeat(30);
    let b_data = pseudo_random(30_000, 31);
    write_file(&src, "Crime Simulator/a.txt", &new_a);
    write_file(&src, "Crime Simulator/same.txt", &same);
    write_file(&src, "Crime Simulator/sub/b.bin", &b_data);
    write_file(&src, "extra.url", b"outside prefix");

    let archive_path = dir.join("game.rar");
    let status = Command::new("rar")
        .args(["a", "-idq", "-ma5"])
        .arg(&archive_path)
        .args(["Crime Simulator", "extra.url"])
        .current_dir(&src)
        .status()
        .unwrap();
    assert!(status.success(), "failed to create RAR test archive");
    assert_eq!(
        reinstall::detect_format(&archive_path).unwrap(),
        reinstall::ArchiveFormat::Rar
    );

    let game_dir = dir.join("Crime Simulator");
    write_file(&game_dir, "a.txt", b"old version of a");
    write_file(&game_dir, "same.txt", &same);
    write_file(&game_dir, "old.txt", b"orphan from previous install");

    let options = ReinstallOptions {
        include_prefix: Some("Crime Simulator/".into()),
        tools: reinstall::ToolConfig::default(),
        deletion: gameup::diff::DeletionOptions {
            confirm_delete: true,
            ..Default::default()
        },
        ..Default::default()
    };
    let plan = reinstall::plan_reinstall(&archive_path, &game_dir, &options).unwrap();
    assert_eq!(plan.format, reinstall::ArchiveFormat::Rar);
    assert_eq!(plan.plan.changed.len(), 2, "only modified + new");
    assert_eq!(plan.plan.unchanged_count, 1);

    let (progress, events) = collect_events();
    reinstall::reinstall_archive(&archive_path, &game_dir, &options, &progress).unwrap();
    assert_eq!(std::fs::read(game_dir.join("a.txt")).unwrap(), new_a);
    assert_eq!(std::fs::read(game_dir.join("same.txt")).unwrap(), same);
    assert_eq!(std::fs::read(game_dir.join("sub/b.bin")).unwrap(), b_data);
    assert!(!game_dir.join("old.txt").exists());
    assert!(
        !game_dir.join("extra.url").exists(),
        "outside prefix not installed"
    );

    let events = events.lock().unwrap();
    assert!(
        events
            .iter()
            .any(|e| matches!(e, UpdateEvent::ReinstallPlanned { .. }))
    );
    assert!(
        events
            .iter()
            .any(|e| matches!(e, UpdateEvent::ReinstallComplete { .. }))
    );

    let _ = std::fs::remove_dir_all(&dir);
}

fn seven_zip_available() -> bool {
    Command::new(seven_zip_tool())
        .arg("i")
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

#[test]
fn seven_zip_archive_falls_back_to_clean_full_reinstall() {
    if !seven_zip_available() {
        eprintln!("skipping: 7z not available");
        return;
    }
    let dir = temp_dir("reinstall-7z");
    let src = dir.join("src");
    std::fs::create_dir_all(src.join("Crime Simulator/sub")).unwrap();
    let new_a = b"new version of a".repeat(50);
    let same = b"identical content that stays unchanged".repeat(30);
    let b_data = pseudo_random(40_000, 21);
    write_file(&src, "Crime Simulator/a.txt", &new_a);
    write_file(&src, "Crime Simulator/same.txt", &same);
    write_file(&src, "Crime Simulator/sub/b.bin", &b_data);
    write_file(&src, "extra.url", b"outside prefix");

    let archive_path = dir.join("game.7z");
    let status = Command::new(seven_zip_tool())
        .args(["a", "-t7z", "-bd"])
        .arg(&archive_path)
        .arg(".")
        .current_dir(&src)
        .status()
        .unwrap();
    assert!(status.success(), "failed to create 7z test archive");

    // Format detection from magic bytes.
    assert_eq!(
        reinstall::detect_format(&archive_path).unwrap(),
        reinstall::ArchiveFormat::SevenZip
    );

    let game_dir = dir.join("Crime Simulator");
    write_file(&game_dir, "a.txt", b"old version of a");
    write_file(&game_dir, "same.txt", &same);
    write_file(&game_dir, "old.txt", b"orphan from previous install");
    write_file(&game_dir, "sub/old2.txt", b"another orphan");

    let options = ReinstallOptions {
        include_prefix: Some("Crime Simulator/".into()),
        tools: reinstall::ToolConfig::default(),
        deletion: gameup::diff::DeletionOptions {
            confirm_delete: true,
            ..Default::default()
        },
        ..Default::default()
    };

    // Plan shows added / modified / deleted entries, without touching the disk.
    let plan = reinstall::plan_reinstall(&archive_path, &game_dir, &options).unwrap();
    assert_eq!(plan.format, reinstall::ArchiveFormat::SevenZip);
    let changed: Vec<_> = plan
        .plan
        .changed
        .iter()
        .map(|c| (c.path.clone(), c.reason))
        .collect();
    assert_eq!(changed.len(), 2, "got {changed:?}");
    assert_eq!(changed[0].0, PathBuf::from("a.txt"));
    assert!(matches!(changed[0].1, ChangeReason::SizeMismatch { .. }));
    assert_eq!(changed[1].0, PathBuf::from("sub/b.bin"));
    assert_eq!(changed[1].1, ChangeReason::Missing);
    assert_eq!(plan.plan.unchanged_count, 1);
    let mut deleted = plan.plan.delete_files.clone();
    deleted.sort();
    assert_eq!(
        deleted,
        vec![PathBuf::from("old.txt"), PathBuf::from("sub/old2.txt")]
    );
    assert_eq!(
        std::fs::read(game_dir.join("a.txt")).unwrap(),
        b"old version of a"
    );

    // Reinstall: old folder is deleted, archive fully unpacked fresh.
    let (progress, events) = collect_events();
    let report =
        reinstall::reinstall_archive(&archive_path, &game_dir, &options, &progress).unwrap();
    assert_eq!(report.extracted_entries, plan.total_entries);
    assert_eq!(std::fs::read(game_dir.join("a.txt")).unwrap(), new_a);
    assert_eq!(std::fs::read(game_dir.join("same.txt")).unwrap(), same);
    assert_eq!(std::fs::read(game_dir.join("sub/b.bin")).unwrap(), b_data);
    assert!(!game_dir.join("old.txt").exists());
    assert!(!game_dir.join("sub/old2.txt").exists());
    assert!(
        !game_dir.join("extra.url").exists(),
        "outside prefix not installed"
    );

    // No staging directory left next to the game folder.
    let leftovers: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n.contains("gameup-staging"))
        .collect();
    assert!(leftovers.is_empty(), "staging leftovers: {leftovers:?}");

    let events = events.lock().unwrap();
    assert!(
        events
            .iter()
            .any(|e| matches!(e, UpdateEvent::ReinstallPlanned { .. }))
    );
    assert!(
        events
            .iter()
            .any(|e| matches!(e, UpdateEvent::ExtractStarted { .. }))
    );
    assert!(
        events
            .iter()
            .any(|e| matches!(e, UpdateEvent::ReinstallComplete { .. }))
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn seven_zip_auto_prefix_applies_single_root_layout() {
    if !seven_zip_available() {
        eprintln!("skipping: 7z not available");
        return;
    }

    let dir = temp_dir("reinstall-7z-auto-prefix");
    let src = dir.join("src");
    write_file(&src, "App/bin/app.txt", b"application payload");
    let archive_path = dir.join("app.7z");
    let status = Command::new(seven_zip_tool())
        .args(["a", "-t7z", "-bd"])
        .arg(&archive_path)
        .arg(".")
        .current_dir(&src)
        .status()
        .unwrap();
    assert!(status.success(), "failed to create 7z test archive");

    let target_dir = dir.join("installed");
    let options = ReinstallOptions {
        include_prefix: None,
        deletion: gameup::diff::DeletionOptions {
            confirm_delete: true,
            ..Default::default()
        },
        ..Default::default()
    };
    let plan = reinstall::plan_reinstall(&archive_path, &target_dir, &options).unwrap();
    assert_eq!(plan.plan.detected_prefix.as_deref(), Some("App/"));

    let (progress, _) = collect_events();
    reinstall::reinstall_archive(&archive_path, &target_dir, &options, &progress).unwrap();
    assert_eq!(
        std::fs::read(target_dir.join("bin/app.txt")).unwrap(),
        b"application payload"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn reinstall_requires_confirmation_and_preserves_kept_files() {
    if !seven_zip_available() {
        eprintln!("skipping reinstall keep test: 7z not found");
        return;
    }

    let dir = temp_dir("reinstall-keep");
    let staging = dir.join("src");
    write_file(&staging, "Game/a.txt", b"new a");
    let archive_path = dir.join("game.7z");
    let status = Command::new(seven_zip_tool())
        .args(["a", "-t7z", "-bd"])
        .arg(&archive_path)
        .arg(".")
        .current_dir(&staging)
        .status()
        .unwrap();
    assert!(status.success(), "failed to create 7z test archive");

    let game_dir = dir.join("Game");
    write_file(&game_dir, "a.txt", b"old a");
    write_file(&game_dir, "delete_me.txt", b"bye");
    write_file(&game_dir, "saves/keep_me.sav", b"important save");

    let unconfirmed = ReinstallOptions {
        include_prefix: Some("Game/".into()),
        ..Default::default()
    };
    let err =
        reinstall::reinstall_archive(&archive_path, &game_dir, &unconfirmed, &Progress::silent())
            .unwrap_err();
    assert!(matches!(
        err,
        reinstall::ReinstallError::DeletionNotConfirmed(_)
    ));
    assert!(game_dir.join("delete_me.txt").exists());
    assert!(game_dir.join("saves/keep_me.sav").exists());

    let mut confirmed = unconfirmed;
    confirmed
        .deletion
        .keep_files
        .insert(PathBuf::from("saves/keep_me.sav"));
    confirmed.deletion.confirm_delete = true;

    let (progress, events) = collect_events();
    let report =
        reinstall::reinstall_archive(&archive_path, &game_dir, &confirmed, &progress).unwrap();

    assert_eq!(
        report.plan.plan.delete_files,
        vec![PathBuf::from("delete_me.txt")]
    );
    assert_eq!(
        report.plan.plan.kept_files,
        vec![PathBuf::from("saves/keep_me.sav")]
    );
    assert_eq!(report.files_kept, vec![PathBuf::from("saves/keep_me.sav")]);
    assert!(!game_dir.join("delete_me.txt").exists());
    assert_eq!(
        std::fs::read(game_dir.join("saves/keep_me.sav")).unwrap(),
        b"important save"
    );
    assert_eq!(std::fs::read(game_dir.join("a.txt")).unwrap(), b"new a");

    let events = events.lock().unwrap();
    assert!(events.iter().any(|e| matches!(
        e,
        UpdateEvent::DeletionWarning { files } if files == &vec![PathBuf::from("delete_me.txt")]
    )));
    assert!(events.iter().any(|e| matches!(
        e,
        UpdateEvent::FileKept { path } if path == &PathBuf::from("saves/keep_me.sav")
    )));

    let _ = std::fs::remove_dir_all(&dir);
}

// The `zip` crate cannot produce split volumes, so fixtures for the split
// archive path are built with the system 7z executable under test.
fn make_split_archive(
    src: &Path,
    archive_base: &Path,
    format_arg: &str,
    volume_size: &str,
    inputs: &[&str],
) {
    let status = Command::new(seven_zip_tool())
        .args(["a", format_arg, "-bd", &format!("-v{volume_size}")])
        .arg(archive_base)
        .args(inputs)
        .current_dir(src)
        .status()
        .unwrap();
    assert!(status.success(), "failed to create split archive fixture");
}

#[test]
fn split_7z_archive_installs_updates_and_reports_missing_volumes() {
    if !seven_zip_available() {
        eprintln!("skipping: 7z not available");
        return;
    }
    let dir = temp_dir("multivolume-7z");
    let src = dir.join("src");
    let a_new = pseudo_random(50_000, 71);
    let b_new = pseudo_random(30_000, 72);
    write_file(&src, "App/a.bin", &a_new);
    write_file(&src, "App/sub/b.bin", &b_new);
    write_file(&src, "App/c.txt", b"hello");

    let base = dir.join("game.7z");
    make_split_archive(&src, &base, "-t7z", "20k", &["App"]);
    let first = dir.join("game.7z.001");
    assert!(first.is_file());
    assert!(dir.join("game.7z.002").is_file());
    assert_eq!(
        reinstall::detect_format(&first).unwrap(),
        reinstall::ArchiveFormat::SevenZip
    );

    let game_dir = dir.join("installed");
    write_file(&game_dir, "a.bin", b"old a");
    write_file(&game_dir, "orphan.txt", b"remove");
    let options = ReinstallOptions {
        include_prefix: Some("App/".into()),
        deletion: gameup::diff::DeletionOptions {
            confirm_delete: true,
            ..Default::default()
        },
        ..Default::default()
    };
    let plan = reinstall::plan_reinstall(&first, &game_dir, &options).unwrap();
    assert_eq!(plan.format, reinstall::ArchiveFormat::SevenZip);
    assert_eq!(plan.plan.changed.len(), 3);
    assert!(plan.archive_size > fs::metadata(&first).unwrap().len());

    reinstall::reinstall_archive(&first, &game_dir, &options, &Progress::silent()).unwrap();
    assert_eq!(fs::read(game_dir.join("a.bin")).unwrap(), a_new);
    assert_eq!(fs::read(game_dir.join("sub/b.bin")).unwrap(), b_new);
    assert_eq!(fs::read(game_dir.join("c.txt")).unwrap(), b"hello");
    assert!(!game_dir.join("orphan.txt").exists());

    // A gap in the volume numbering is detected before invoking 7z.
    let second = dir.join("game.7z.002");
    let backup = dir.join("game.7z.002.hidden");
    fs::rename(&second, &backup).unwrap();
    let err = reinstall::plan_reinstall(&first, &game_dir, &options).unwrap_err();
    assert!(
        matches!(err, reinstall::ReinstallError::MissingVolume(ref p) if p == &second),
        "got {err:?}"
    );

    // A missing final volume is reported clearly by the tool mapping.
    let last = fs::read_dir(&dir)
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .and_then(|n| n.strip_prefix("game.7z."))
                .is_some_and(|suffix| suffix.bytes().all(|b| b.is_ascii_digit()))
        })
        .max()
        .unwrap();
    let last_backup = dir.join("last.hidden");
    fs::rename(&last, &last_backup).unwrap();
    fs::rename(&backup, &second).unwrap();
    let err = reinstall::plan_reinstall(&first, &game_dir, &options).unwrap_err();
    assert!(
        matches!(err, reinstall::ReinstallError::IncompleteVolumes { .. }),
        "got {err:?}"
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn split_zip_archive_uses_reinstall_path_and_missing_volume_fails() {
    if !seven_zip_available() {
        eprintln!("skipping: 7z not available");
        return;
    }
    let dir = temp_dir("multivolume-zip");
    let src = dir.join("src");
    let a_new = pseudo_random(50_000, 81);
    let b_new = pseudo_random(30_000, 82);
    write_file(&src, "App/a.bin", &a_new);
    write_file(&src, "App/sub/b.bin", &b_new);

    let base = dir.join("game.zip");
    make_split_archive(&src, &base, "-tzip", "20k", &["App"]);
    let first = dir.join("game.zip.001");
    assert!(first.is_file());
    assert_eq!(
        reinstall::detect_format(&first).unwrap(),
        reinstall::ArchiveFormat::Zip
    );

    let game_dir = dir.join("installed");
    write_file(&game_dir, "a.bin", b"old a");
    write_file(&game_dir, "orphan.txt", b"remove");
    let options = ReinstallOptions {
        include_prefix: Some("App/".into()),
        deletion: gameup::diff::DeletionOptions {
            confirm_delete: true,
            ..Default::default()
        },
        ..Default::default()
    };

    // The CLI routes a split ZIP to the reinstall path instead of trying
    // selective ZIP parsing on one volume.
    let bin = env!("CARGO_BIN_EXE_gameup");
    let plan = Command::new(bin)
        .args(["plan", "--archive"])
        .arg(&first)
        .args(["--target-dir"])
        .arg(&game_dir)
        .args(["--prefix", "App/"])
        .output()
        .unwrap();
    assert!(
        plan.status.success(),
        "{}",
        String::from_utf8_lossy(&plan.stderr)
    );
    let plan_stdout = String::from_utf8_lossy(&plan.stdout);
    assert!(
        plan_stdout.contains("Full reinstall (ZIP) planned"),
        "{plan_stdout}"
    );
    let update = Command::new(bin)
        .args(["update", "--archive"])
        .arg(&first)
        .args(["--target-dir"])
        .arg(&game_dir)
        .args(["--prefix", "App/", "--confirm-delete"])
        .output()
        .unwrap();
    assert!(
        update.status.success(),
        "{}",
        String::from_utf8_lossy(&update.stderr)
    );
    assert_eq!(fs::read(game_dir.join("a.bin")).unwrap(), a_new);
    assert_eq!(fs::read(game_dir.join("sub/b.bin")).unwrap(), b_new);
    assert!(!game_dir.join("orphan.txt").exists());

    // A missing final volume (7z writes its error to stdout for split ZIP).
    let last = dir
        .read_dir()
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .and_then(|n| n.strip_prefix("game.zip."))
                .is_some_and(|suffix| suffix.bytes().all(|b| b.is_ascii_digit()))
        })
        .max()
        .unwrap();
    let last_backup = dir.join("zip-last.hidden");
    fs::rename(&last, &last_backup).unwrap();
    let err = reinstall::plan_reinstall(&first, &game_dir, &options).unwrap_err();
    assert!(
        matches!(err, reinstall::ReinstallError::IncompleteVolumes { .. }),
        "got {err:?}"
    );
    fs::rename(&last_backup, &last).unwrap();

    let second = dir.join("game.zip.002");
    fs::rename(&second, dir.join("game.zip.002.hidden")).unwrap();
    let err = reinstall::plan_reinstall(&first, &game_dir, &options).unwrap_err();
    assert!(
        matches!(err, reinstall::ReinstallError::MissingVolume(ref p) if p == &second),
        "got {err:?}"
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn multipart_rar_installs_and_reports_missing_volume() {
    if !seven_zip_available() || !rar_available() {
        eprintln!("skipping: 7z or rar not available");
        return;
    }
    let dir = temp_dir("multivolume-rar");
    let src = dir.join("src");
    let a_new = pseudo_random(50_000, 91);
    let b_new = pseudo_random(30_000, 92);
    write_file(&src, "App/a.bin", &a_new);
    write_file(&src, "App/sub/b.bin", &b_new);

    let base = dir.join("game.rar");
    let status = Command::new("rar")
        .args(["a", "-idq", "-ma5", "-v20k"])
        .arg(&base)
        .arg("App")
        .current_dir(&src)
        .status()
        .unwrap();
    assert!(status.success(), "failed to create multi-part RAR fixture");
    let first = dir.join("game.part1.rar");
    assert!(first.is_file(), "expected multi-part RAR volume names");
    assert!(dir.join("game.part2.rar").is_file());

    let game_dir = dir.join("installed");
    write_file(&game_dir, "a.bin", b"old a");
    write_file(&game_dir, "orphan.txt", b"remove");
    let options = ReinstallOptions {
        include_prefix: Some("App/".into()),
        deletion: gameup::diff::DeletionOptions {
            confirm_delete: true,
            ..Default::default()
        },
        ..Default::default()
    };
    let plan = reinstall::plan_reinstall(&first, &game_dir, &options).unwrap();
    assert_eq!(plan.format, reinstall::ArchiveFormat::Rar);
    assert_eq!(plan.plan.changed.len(), 2);
    reinstall::reinstall_archive(&first, &game_dir, &options, &Progress::silent()).unwrap();
    assert_eq!(fs::read(game_dir.join("a.bin")).unwrap(), a_new);
    assert_eq!(fs::read(game_dir.join("sub/b.bin")).unwrap(), b_new);
    assert!(!game_dir.join("orphan.txt").exists());

    let second = dir.join("game.part2.rar");
    fs::rename(&second, dir.join("game.part2.rar.hidden")).unwrap();
    let err = reinstall::plan_reinstall(&first, &game_dir, &options).unwrap_err();
    assert!(
        matches!(err, reinstall::ReinstallError::MissingVolume(ref p) if p == &second),
        "got {err:?}"
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn cli_plan_displays_auto_detected_prefix() {
    let dir = temp_dir("cli-auto-prefix");
    let zip_path = dir.join("app.zip");
    build_zip(&zip_path, &[("App/a.txt", b"a")]);

    let bin = env!("CARGO_BIN_EXE_gameup");
    let out = Command::new(bin)
        .args(["plan", "--archive"])
        .arg(&zip_path)
        .args(["--target-dir"])
        .arg(dir.join("installed"))
        .output()
        .unwrap();

    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        stdout.contains("Detected archive prefix: App/"),
        "stdout: {stdout}"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn cli_non_interactive_update_requires_confirm_delete_and_supports_keep() {
    let dir = temp_dir("cli-confirm-keep");
    let zip_path = dir.join("update.zip");
    build_zip(&zip_path, &[("a.txt", b"v2")]);

    let game_dir = dir.join("game");
    write_file(&game_dir, "a.txt", b"v1");
    write_file(&game_dir, "old.txt", b"remove me");
    write_file(&game_dir, "keep.txt", b"preserve me");

    let bin = env!("CARGO_BIN_EXE_gameup");

    // Non-interactive update without --confirm-delete must fail and touch nothing.
    let out = Command::new(bin)
        .args([
            "update",
            "--archive",
            zip_path.to_str().unwrap(),
            "--game-dir",
            game_dir.to_str().unwrap(),
        ])
        .stdin(std::process::Stdio::null())
        .output()
        .unwrap();
    assert!(!out.status.success(), "unconfirmed CLI deletion must fail");
    assert_eq!(std::fs::read(game_dir.join("a.txt")).unwrap(), b"v1");
    assert!(game_dir.join("old.txt").exists());
    assert!(game_dir.join("keep.txt").exists());

    // With --keep and --confirm-delete, only non-kept orphan is deleted.
    let out = Command::new(bin)
        .args([
            "update",
            "--archive",
            zip_path.to_str().unwrap(),
            "--game-dir",
            game_dir.to_str().unwrap(),
            "--keep",
            "keep.txt",
            "--confirm-delete",
        ])
        .stdin(std::process::Stdio::null())
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "confirmed CLI update failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(std::fs::read(game_dir.join("a.txt")).unwrap(), b"v2");
    assert!(!game_dir.join("old.txt").exists());
    assert_eq!(
        std::fs::read(game_dir.join("keep.txt")).unwrap(),
        b"preserve me"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn leech_session_on_existing_save_data_does_not_hang() {
    // A leech session whose save_dir already holds data from an earlier
    // session on the same torrent must still become ready: the TUI torrent
    // flow plans into the work dir (leaving the downloaded pieces there) and
    // then runs a second session against the same save_dir.
    let dir = temp_dir("reused-save-dir");
    let archive = dir.join("game.zip");
    build_zip(&archive, &[("a.txt", b"alpha"), ("b.txt", b"beta")]);
    let target = dir.join("install");

    let bytes = torrent::create_torrent_bytes(&archive, 32 * 1024).unwrap();
    let seed_port = torrent::pick_free_port().unwrap();
    let mut seeder = Seeder::start(bytes.clone(), &archive, seed_port, false).unwrap();

    let save_dir = dir.join("work");
    let progress = Progress::new(|_| {});
    let options = SelectiveOptions {
        deletion: gameup::diff::DeletionOptions {
            confirm_delete: true,
            ..Default::default()
        },
        disk: gameup::disk::DiskBudgetOptions::default(),
        ..Default::default()
    };
    let reinstall_options = ReinstallOptions {
        deletion: gameup::diff::DeletionOptions {
            confirm_delete: true,
            ..Default::default()
        },
        disk: gameup::disk::DiskBudgetOptions::default(),
        ..Default::default()
    };
    let config = |port: u16| TorrentConfig {
        save_dir: save_dir.clone(),
        listen_port: port,
        initial_peers: vec![format!("127.0.0.1:{seed_port}")],
        enable_dht: false,
        enable_lsd: false,
        enable_upnp: false,
        timeout: Duration::from_secs(15),
        ..TorrentConfig::default()
    };

    // First session: plans (and downloads into save_dir), like the TUI plan.
    let reader = gameup::torrent::TorrentReader::open(
        TorrentSourceSpec::Bytes(bytes.clone()),
        config(torrent::pick_free_port().unwrap()),
    )
    .unwrap();
    updater::plan_from_open_torrent(reader, &target, &options, &progress).unwrap();
    assert!(
        save_dir.join("game.zip").exists(),
        "plan left data in save_dir"
    );

    // Second session on the same save_dir: must not hang waiting for a hash
    // check that a paused torrent never runs.
    let outcome = updater::update_from_torrent_auto(
        TorrentSourceSpec::Bytes(bytes.clone()),
        config(torrent::pick_free_port().unwrap()),
        &target,
        &options,
        &reinstall_options,
        false,
        &progress,
    )
    .unwrap();
    assert!(matches!(outcome, updater::UpdateOutcome::Selective(_)));
    assert_eq!(std::fs::read(target.join("a.txt")).unwrap(), b"alpha");
    assert_eq!(std::fs::read(target.join("b.txt")).unwrap(), b"beta");

    seeder.tick();
    let _ = std::fs::remove_dir_all(&dir);
}
