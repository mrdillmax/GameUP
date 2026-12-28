//! Integration tests for T16 / SPEC C20: SHA-256 archive fingerprint display
//! and verification before planning, extracting, or modifying the target.

use gameup::fingerprint::{self, FingerprintError};
use gameup::flow::{self, Action, FlowError, RunRequest, SourceMode};
use gameup::updater::Progress;
use std::collections::BTreeSet;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT_ID: AtomicU64 = AtomicU64::new(1);

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "gameup-fingerprint-{tag}-{}-{id}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn write_zip(path: &Path, entries: &[(&str, &[u8])]) {
    let file = fs::File::create(path).unwrap();
    let mut writer = zip::ZipWriter::new(file);
    let options = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated);
    for (name, data) in entries {
        writer.start_file(*name, options).unwrap();
        writer.write_all(data).unwrap();
    }
    writer.finish().unwrap();
}

fn archive_request(archive: &Path, target: &Path, expected_sha256: Option<String>) -> RunRequest {
    RunRequest {
        action: Action::Update,
        source_mode: SourceMode::Archive,
        source: archive.display().to_string(),
        target: target.to_path_buf(),
        prefix: None,
        force_reinstall: false,
        manifest: false,
        history: false,
        delete_orphans: false,
        low_space: false,
        confirm_delete: false,
        keep_files: BTreeSet::new(),
        dht: false,
        lsd: false,
        peers: Vec::new(),
        download_limit_kib: 0,
        upload_limit_kib: 0,
        max_connections: 0,
        listen_port: 0,
        include_filters: Vec::new(),
        exclude_filters: Vec::new(),
        expected_sha256,
    }
}

#[test]
fn sha256_file_matches_known_vectors() {
    let tmp = TempDir::new("vectors");
    let empty = tmp.path().join("empty.bin");
    fs::write(&empty, b"").unwrap();
    assert_eq!(
        fingerprint::compute_file_sha256(&empty).unwrap(),
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
    );

    let abc = tmp.path().join("abc.bin");
    fs::write(&abc, b"abc").unwrap();
    assert_eq!(
        fingerprint::compute_file_sha256(&abc).unwrap(),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
}

#[test]
fn plan_and_run_display_and_verify_matching_sha256() {
    let tmp = TempDir::new("match");
    let archive = tmp.path().join("app.zip");
    let target = tmp.path().join("target");
    fs::create_dir_all(&target).unwrap();
    fs::write(target.join("a.txt"), b"old").unwrap();
    write_zip(&archive, &[("a.txt", b"new-content")]);

    let digest = fingerprint::compute_file_sha256(&archive).unwrap();
    let req = archive_request(&archive, &target, Some(format!("SHA256:{}", digest.to_uppercase())));
    let outcome = flow::plan_work(&req, None, &Progress::silent()).unwrap();
    assert_eq!(outcome.sha256(), Some(digest.as_str()));

    flow::run_work(&req, None, &Progress::silent()).unwrap();
    assert_eq!(fs::read(target.join("a.txt")).unwrap(), b"new-content");
}

#[test]
fn wrong_sha256_fails_before_target_is_modified() {
    let tmp = TempDir::new("mismatch");
    let archive = tmp.path().join("app.zip");
    let target = tmp.path().join("target");
    fs::create_dir_all(&target).unwrap();
    fs::write(target.join("a.txt"), b"untouched").unwrap();
    write_zip(&archive, &[("a.txt", b"replacement")]);

    let wrong = "0".repeat(64);
    let req = archive_request(&archive, &target, Some(wrong.clone()));
    let err = flow::run_work(&req, None, &Progress::silent()).unwrap_err();
    assert!(matches!(
        err,
        FlowError::Fingerprint(FingerprintError::Mismatch { expected, .. }) if expected == wrong
    ));
    assert_eq!(fs::read(target.join("a.txt")).unwrap(), b"untouched");
}

#[test]
fn cli_plan_prints_fingerprint_and_update_rejects_mismatch() {
    let tmp = TempDir::new("cli");
    let archive = tmp.path().join("app.zip");
    let target = tmp.path().join("target");
    fs::create_dir_all(&target).unwrap();
    fs::write(target.join("a.txt"), b"keep").unwrap();
    write_zip(&archive, &[("a.txt", b"changed")]);

    let digest = fingerprint::compute_file_sha256(&archive).unwrap();
    let bin = env!("CARGO_BIN_EXE_gameup");

    let plan_out = Command::new(bin)
        .args([
            "plan",
            "--archive",
            &archive.display().to_string(),
            "--target-dir",
            &target.display().to_string(),
        ])
        .output()
        .unwrap();
    assert!(
        plan_out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&plan_out.stderr)
    );
    let stdout = String::from_utf8_lossy(&plan_out.stdout);
    assert!(
        stdout.contains(&format!("SHA-256 fingerprint: {digest}")),
        "stdout: {stdout}"
    );

    let bad_out = Command::new(bin)
        .args([
            "update",
            "--archive",
            &archive.display().to_string(),
            "--target-dir",
            &target.display().to_string(),
            "--sha256",
            &"f".repeat(64),
        ])
        .output()
        .unwrap();
    assert!(!bad_out.status.success());
    let stderr = String::from_utf8_lossy(&bad_out.stderr);
    assert!(stderr.contains("SHA-256 mismatch"), "stderr: {stderr}");
    assert_eq!(fs::read(target.join("a.txt")).unwrap(), b"keep");
}
