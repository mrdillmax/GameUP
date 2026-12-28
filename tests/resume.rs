//! Resume interrupted torrent updates (SPEC C13): persist partial piece data
//! and state, continue on the next run with only the remaining pieces, remove
//! the artifacts on success, and remove them on an explicit discard.

use gameup::disk::DiskBudgetOptions;
use gameup::reinstall::ReinstallOptions;
use gameup::resume;
use gameup::torrent::{self, Seeder, TorrentConfig, TorrentReader, TorrentError, TorrentSourceSpec};
use gameup::updater::{self, Progress, SelectiveOptions, UpdateEvent};
use gameup::ziparch::ZipArchive;
use std::fs::File;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

fn temp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("gameup-resume-{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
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

fn selective_options() -> SelectiveOptions {
    SelectiveOptions {
        deletion: gameup::diff::DeletionOptions {
            confirm_delete: true,
            ..Default::default()
        },
        ..Default::default()
    }
}

fn reinstall_options() -> ReinstallOptions {
    ReinstallOptions {
        deletion: gameup::diff::DeletionOptions {
            confirm_delete: true,
            ..Default::default()
        },
        disk: DiskBudgetOptions::default(),
        ..Default::default()
    }
}

struct ConfigArgs {
    save_dir: PathBuf,
    resume_root: PathBuf,
    listen_port: u16,
    seed_port: u16,
    cancel: Option<Arc<AtomicBool>>,
    discard_resume: bool,
}

fn torrent_config(args: ConfigArgs) -> TorrentConfig {
    TorrentConfig {
        save_dir: args.save_dir,
        listen_port: args.listen_port,
        initial_peers: vec![format!("127.0.0.1:{}", args.seed_port)],
        enable_dht: false,
        enable_lsd: false,
        enable_upnp: false,
        download_limit: 0,
        upload_limit: 0,
        max_connections: 0,
        timeout: Duration::from_secs(30),
        resume_root: Some(args.resume_root),
        discard_resume: args.discard_resume,
        cancel: args.cancel,
    }
}

fn fresh_port_avoiding(seed_port: u16) -> u16 {
    let mut port = torrent::pick_free_port().unwrap();
    while port == seed_port {
        port = torrent::pick_free_port().unwrap();
    }
    port
}

type Payload = (Vec<u8>, Vec<u8>, Vec<u8>);

fn archive_files() -> Payload {
    (
        pseudo_random(90_000, 1),
        pseudo_random(90_000, 2),
        pseudo_random(90_000, 3),
    )
}

fn build_fixture(dir: &Path) -> (PathBuf, Vec<u8>, Payload) {
    let archive = dir.join("app.zip");
    let data = archive_files();
    build_zip(
        &archive,
        &[
            ("one.bin", &data.0),
            ("two.bin", &data.1),
            ("three.bin", &data.2),
        ],
    );
    let bytes = torrent::create_torrent_bytes(&archive, 32 * 1024).unwrap();
    (archive, bytes, data)
}

/// Run an update that requests cancellation when the second changed file
/// starts, leaving the first file written and the rest partial.
fn interrupt_after_first_file(
    bytes: &[u8],
    target: &Path,
    work: &Path,
    resume_root: &Path,
    seed_port: u16,
    seeder: &mut Seeder,
) -> updater::UpdateError {
    let cancel = Arc::new(AtomicBool::new(false));
    let progress_cancel = cancel.clone();
    let progress = Progress::new(move |event: &UpdateEvent| {
        if let UpdateEvent::FileStarted { index: 1, .. } = event {
            progress_cancel.store(true, Ordering::SeqCst);
        }
    });
    let error = updater::selective_update_from_torrent(
        TorrentSourceSpec::Bytes(bytes.to_vec()),
        torrent_config(ConfigArgs {
            save_dir: work.to_path_buf(),
            resume_root: resume_root.to_path_buf(),
            listen_port: fresh_port_avoiding(seed_port),
            seed_port,
            cancel: Some(cancel),
            discard_resume: false,
        }),
        target,
        &selective_options(),
        &progress,
    )
    .expect_err("the cancelled update must not report success");
    seeder.tick();
    error
}

fn assert_no_resume_artifacts(root: &Path, key: &str) {
    assert!(resume::lookup(root, key).unwrap().is_none());
    assert!(!resume::entry_dir(root, key).unwrap().exists());
    assert!(!resume::state_path(root, key).unwrap().exists());
}

#[test]
fn cancelled_open_leaves_no_fresh_resume_artifacts() {
    let dir = temp_dir("resume-cancel-open");
    let (_archive, bytes, _data) = build_fixture(&dir);
    let resume_root = dir.join("resume");
    let key = resume::source_key(&TorrentSourceSpec::Bytes(bytes.clone()));
    let cancel = Arc::new(AtomicBool::new(true));
    let err = match TorrentReader::open(
        TorrentSourceSpec::Bytes(bytes),
        torrent_config(ConfigArgs {
            save_dir: dir.join("work"),
            resume_root: resume_root.clone(),
            listen_port: torrent::pick_free_port().unwrap(),
            seed_port: 0,
            cancel: Some(cancel),
            discard_resume: false,
        }),
    ) {
        Ok(_) => panic!("a pre-cancelled open must stop before metadata wait"),
        Err(err) => err,
    };
    assert!(matches!(err, TorrentError::Interrupted), "got {err:?}");
    assert_no_resume_artifacts(&resume_root, &key);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn interrupted_update_resumes_to_matching_crc_and_cleans_up_on_success() {
    let dir = temp_dir("resume-default-cleanup");
    let (archive, bytes, data) = build_fixture(&dir);
    let archive_len = std::fs::metadata(&archive).unwrap().len();

    let seed_port = torrent::pick_free_port().unwrap();
    let mut seeder = Seeder::start(bytes.clone(), &archive, seed_port, false).unwrap();
    let target = dir.join("target");
    std::fs::create_dir_all(&target).unwrap();
    let resume_root = dir.join("resume");
    let key = resume::source_key(&TorrentSourceSpec::Bytes(bytes.clone()));
    assert_eq!(key.len(), 40);
    assert!(key.chars().all(|c| c.is_ascii_hexdigit()));

    let error = interrupt_after_first_file(
        &bytes,
        &target,
        &dir.join("work-1"),
        &resume_root,
        seed_port,
        &mut seeder,
    );
    assert!(
        matches!(error, updater::UpdateError::Interrupted),
        "cancellation must report an interruption, got {error:?}"
    );

    let info = resume::lookup(&resume_root, &key)
        .unwrap()
        .expect("interrupted update leaves resume artifacts");
    assert_eq!(info.state.info_hash, key);
    assert_eq!(info.state.name, "app.zip");
    assert_eq!(info.state.file_name, "app.zip");
    assert_eq!(info.state.total_size, archive_len);
    assert_eq!(info.state.piece_length, 32 * 1024);
    assert_eq!(
        info.state.num_pieces as u64,
        archive_len.div_ceil(info.state.piece_length)
    );
    assert!(info.allocated_bytes > 0, "partial pieces occupy disk");
    assert!(target.join("one.bin").exists(), "first file was written");
    assert!(!target.join("two.bin").exists());
    assert!(!target.join("three.bin").exists());
    // Remove the already-written first file so the resumed run must rewrite
    // every entry; requesting fewer than all pieces still proves the saved
    // pieces from the interrupted run were reused instead of downloaded again.
    std::fs::remove_file(target.join("one.bin")).unwrap();

    // Next run continues from the saved pieces and completes cleanly.
    let report = updater::selective_update_from_torrent(
        TorrentSourceSpec::Bytes(bytes.clone()),
        torrent_config(ConfigArgs {
            save_dir: dir.join("work-2"),
            resume_root: resume_root.clone(),
            listen_port: fresh_port_avoiding(seed_port),
            seed_port,
            cancel: None,
            discard_resume: false,
        }),
        &target,
        &selective_options(),
        &Progress::silent(),
    )
    .unwrap();
    seeder.tick();

    assert_eq!(report.files_written, 3, "all three entries were rewritten");
    assert_eq!(std::fs::read(target.join("one.bin")).unwrap(), data.0);
    assert_eq!(std::fs::read(target.join("two.bin")).unwrap(), data.1);
    assert_eq!(std::fs::read(target.join("three.bin")).unwrap(), data.2);

    let transfer = report.torrent.as_ref().expect("torrent stats");
    assert!(
        transfer.pieces_requested < transfer.pieces_total,
        "resumed run must not re-request saved pieces: {} of {}",
        transfer.pieces_requested,
        transfer.pieces_total
    );
    assert!(
        transfer.requested_piece_bytes < archive_len,
        "resumed run transferred only the remaining pieces: {} of {archive_len}",
        transfer.requested_piece_bytes
    );

    // CRC check against the ZIP central directory.
    let zip = ZipArchive::open(&archive).unwrap();
    for entry in &zip.entries {
        let local = target.join(&entry.filename);
        let (crc, size) = gameup::diff::file_crc32(&local).unwrap();
        assert_eq!(size, entry.uncompressed_size, "{}", entry.filename);
        assert_eq!(crc, entry.crc32, "{}", entry.filename);
    }

    // Default cleanup: successful completion removes the resume artifacts.
    assert_no_resume_artifacts(&resume_root, &key);

    drop(seeder);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn successful_torrent_update_creates_no_resume_artifacts() {
    let dir = temp_dir("resume-clean-success");
    let (archive, bytes, data) = build_fixture(&dir);
    let seed_port = torrent::pick_free_port().unwrap();
    let mut seeder = Seeder::start(bytes.clone(), &archive, seed_port, false).unwrap();
    let target = dir.join("target");
    std::fs::create_dir_all(&target).unwrap();
    let resume_root = dir.join("resume");
    let key = resume::source_key(&TorrentSourceSpec::Bytes(bytes.clone()));

    let report = updater::selective_update_from_torrent(
        TorrentSourceSpec::Bytes(bytes.clone()),
        torrent_config(ConfigArgs {
            save_dir: dir.join("work"),
            resume_root: resume_root.clone(),
            listen_port: fresh_port_avoiding(seed_port),
            seed_port,
            cancel: None,
            discard_resume: false,
        }),
        &target,
        &selective_options(),
        &Progress::silent(),
    )
    .unwrap();
    seeder.tick();
    assert_eq!(report.files_written, 3);
    assert_eq!(std::fs::read(target.join("one.bin")).unwrap(), data.0);
    assert_eq!(std::fs::read(target.join("two.bin")).unwrap(), data.1);
    assert_eq!(std::fs::read(target.join("three.bin")).unwrap(), data.2);
    assert_no_resume_artifacts(&resume_root, &key);

    drop(seeder);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn explicit_discard_removes_resume_artifacts() {
    let dir = temp_dir("resume-discard");
    let (archive, bytes, _data) = build_fixture(&dir);
    let seed_port = torrent::pick_free_port().unwrap();
    let mut seeder = Seeder::start(bytes.clone(), &archive, seed_port, false).unwrap();
    let target = dir.join("target");
    std::fs::create_dir_all(&target).unwrap();
    let resume_root = dir.join("resume");
    let key = resume::source_key(&TorrentSourceSpec::Bytes(bytes.clone()));

    let error = interrupt_after_first_file(
        &bytes,
        &target,
        &dir.join("work-1"),
        &resume_root,
        seed_port,
        &mut seeder,
    );
    assert!(matches!(error, updater::UpdateError::Interrupted));
    assert!(resume::lookup(&resume_root, &key).unwrap().is_some());

    resume::discard(&resume_root, &key).unwrap();
    assert_no_resume_artifacts(&resume_root, &key);

    drop(seeder);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn discard_resume_option_starts_fresh_and_cleans_up() {
    let dir = temp_dir("resume-discard-option");
    let (archive, bytes, data) = build_fixture(&dir);
    let seed_port = torrent::pick_free_port().unwrap();
    let mut seeder = Seeder::start(bytes.clone(), &archive, seed_port, false).unwrap();
    let target = dir.join("target");
    std::fs::create_dir_all(&target).unwrap();
    let resume_root = dir.join("resume");
    let key = resume::source_key(&TorrentSourceSpec::Bytes(bytes.clone()));

    let error = interrupt_after_first_file(
        &bytes,
        &target,
        &dir.join("work-1"),
        &resume_root,
        seed_port,
        &mut seeder,
    );
    assert!(matches!(error, updater::UpdateError::Interrupted));
    assert!(resume::lookup(&resume_root, &key).unwrap().is_some());
    std::fs::remove_file(target.join("one.bin")).unwrap();

    let report = updater::selective_update_from_torrent(
        TorrentSourceSpec::Bytes(bytes.clone()),
        torrent_config(ConfigArgs {
            save_dir: dir.join("work-2"),
            resume_root: resume_root.clone(),
            listen_port: fresh_port_avoiding(seed_port),
            seed_port,
            cancel: None,
            discard_resume: true,
        }),
        &target,
        &selective_options(),
        &Progress::silent(),
    )
    .unwrap();
    seeder.tick();
    assert_eq!(report.files_written, 3);
    assert_eq!(std::fs::read(target.join("one.bin")).unwrap(), data.0);
    assert_eq!(std::fs::read(target.join("two.bin")).unwrap(), data.1);
    assert_eq!(std::fs::read(target.join("three.bin")).unwrap(), data.2);
    let transfer = report.torrent.as_ref().expect("torrent stats");
    assert_eq!(
        transfer.pieces_requested, transfer.pieces_total,
        "discarding saved data must force a fresh full download"
    );
    assert_no_resume_artifacts(&resume_root, &key);

    drop(seeder);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn auto_resume_torrent_update_keeps_and_clears_resume_state() {
    // `update_from_torrent_auto` also has to keep resume data on interruption
    // and remove it after a successful selective or reinstall path.
    let dir = temp_dir("resume-auto");
    let (archive, bytes, data) = build_fixture(&dir);
    let seed_port = torrent::pick_free_port().unwrap();
    let mut seeder = Seeder::start(bytes.clone(), &archive, seed_port, false).unwrap();
    let target = dir.join("target");
    std::fs::create_dir_all(&target).unwrap();
    let resume_root = dir.join("resume");
    let key = resume::source_key(&TorrentSourceSpec::Bytes(bytes.clone()));

    let error = interrupt_after_first_file(
        &bytes,
        &target,
        &dir.join("work-1"),
        &resume_root,
        seed_port,
        &mut seeder,
    );
    assert!(matches!(error, updater::UpdateError::Interrupted));
    assert!(resume::lookup(&resume_root, &key).unwrap().is_some());

    let outcome = updater::update_from_torrent_auto(
        TorrentSourceSpec::Bytes(bytes.clone()),
        torrent_config(ConfigArgs {
            save_dir: dir.join("work-2"),
            resume_root: resume_root.clone(),
            listen_port: fresh_port_avoiding(seed_port),
            seed_port,
            cancel: None,
            discard_resume: false,
        }),
        &target,
        &selective_options(),
        &reinstall_options(),
        false,
        &Progress::silent(),
    )
    .unwrap();
    seeder.tick();
    match outcome {
        updater::UpdateOutcome::Selective(report) => {
            assert_eq!(report.files_written, 2);
        }
        updater::UpdateOutcome::Reinstall(_) => panic!("ZIP should update selectively"),
    }
    assert_eq!(std::fs::read(target.join("one.bin")).unwrap(), data.0);
    assert_eq!(std::fs::read(target.join("two.bin")).unwrap(), data.1);
    assert_eq!(std::fs::read(target.join("three.bin")).unwrap(), data.2);
    assert_no_resume_artifacts(&resume_root, &key);

    drop(seeder);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn resumed_force_reinstall_cleans_resume_and_full_download_temp() {
    let dir = temp_dir("resume-reinstall");
    let (archive, bytes, data) = build_fixture(&dir);
    let seed_port = torrent::pick_free_port().unwrap();
    let mut seeder = Seeder::start(bytes.clone(), &archive, seed_port, false).unwrap();
    let target = dir.join("target");
    std::fs::create_dir_all(&target).unwrap();
    let resume_root = dir.join("resume");
    let key = resume::source_key(&TorrentSourceSpec::Bytes(bytes.clone()));

    let error = interrupt_after_first_file(
        &bytes,
        &target,
        &dir.join("work-1"),
        &resume_root,
        seed_port,
        &mut seeder,
    );
    assert!(matches!(error, updater::UpdateError::Interrupted));
    assert!(resume::lookup(&resume_root, &key).unwrap().is_some());

    let work2 = dir.join("work-2");
    let outcome = updater::update_from_torrent_auto(
        TorrentSourceSpec::Bytes(bytes.clone()),
        torrent_config(ConfigArgs {
            save_dir: work2.clone(),
            resume_root: resume_root.clone(),
            listen_port: fresh_port_avoiding(seed_port),
            seed_port,
            cancel: None,
            discard_resume: false,
        }),
        &target,
        &selective_options(),
        &reinstall_options(),
        true,
        &Progress::silent(),
    )
    .unwrap();
    seeder.tick();
    assert!(matches!(outcome, updater::UpdateOutcome::Reinstall(_)));
    assert_eq!(std::fs::read(target.join("one.bin")).unwrap(), data.0);
    assert_eq!(std::fs::read(target.join("two.bin")).unwrap(), data.1);
    assert_eq!(std::fs::read(target.join("three.bin")).unwrap(), data.2);
    assert_no_resume_artifacts(&resume_root, &key);
    let leaked_temp = std::fs::read_dir(&work2)
        .unwrap()
        .filter_map(Result::ok)
        .any(|entry| entry.file_name().to_string_lossy().contains(".full-"));
    assert!(!leaked_temp, "temporary full archive download must be removed");

    drop(seeder);
    let _ = std::fs::remove_dir_all(&dir);
}
