use gameup::doctor::{self, CheckStatus, DoctorOptions};
use std::fs::File;
use std::io::Write;
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::Command;

fn temp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("gameup-doctor-{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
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

fn seven_zip_available() -> bool {
    let tool = std::env::var_os("GAMEUP_7Z").unwrap_or_else(|| "7z".into());
    Command::new(tool)
        .arg("i")
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

fn passing_options(dir: &Path) -> DoctorOptions {
    let archive = dir.join("app.zip");
    build_zip(&archive, &[("App/a.txt", b"alpha"), ("App/b.txt", b"beta")]);
    DoctorOptions {
        seven_zip: None,
        target_dir: Some(dir.join("target")),
        archive: Some(archive),
        port: Some(0),
        config_dir: Some(dir.join("config")),
        cache_dir: Some(dir.join("cache")),
    }
}

#[test]
fn doctor_reports_pass_for_each_environment_check() {
    if !seven_zip_available() {
        eprintln!("skipping: 7z not available");
        return;
    }
    let dir = temp_dir("pass");
    let options = passing_options(&dir);
    let report = doctor::run_doctor(&options);
    assert!(report.is_ok(), "{:?}", report.checks);

    let names: Vec<&str> = report.checks.iter().map(|c| c.name.as_str()).collect();
    for expected in [
        "7z availability",
        "RAR support",
        "permissions",
        "free disk space",
        "network/port",
        "archive readability",
    ] {
        assert!(
            names.contains(&expected),
            "missing check '{expected}': {names:?}"
        );
    }
    for check in &report.checks {
        assert_eq!(check.status, CheckStatus::Pass, "{check:?}");
        assert!(!check.message.is_empty(), "{check:?}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn doctor_omits_archive_check_when_no_archive_is_given() {
    let dir = temp_dir("no-archive");
    let options = DoctorOptions {
        archive: None,
        ..passing_options(&dir)
    };
    let report = doctor::run_doctor(&options);
    assert!(report.is_ok(), "{:?}", report.checks);
    assert!(
        !report
            .checks
            .iter()
            .any(|c| c.name == "archive readability"),
        "unexpected archive check without --archive: {:?}",
        report.checks
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn doctor_reports_actionable_failures() {
    let dir = temp_dir("fail");
    let occupied = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let occupied_port = occupied.local_addr().unwrap().port();
    let not_a_dir = dir.join("file-target");
    std::fs::write(&not_a_dir, b"plain file").unwrap();

    let options = DoctorOptions {
        seven_zip: Some(dir.join("no-such-7z")),
        target_dir: Some(not_a_dir),
        archive: Some(dir.join("missing-archive.zip")),
        port: Some(occupied_port),
        config_dir: Some(dir.join("config")),
        cache_dir: Some(dir.join("cache")),
    };
    let report = doctor::run_doctor(&options);
    assert!(!report.is_ok());
    assert!(report.failure_count() >= 5, "{:?}", report.checks);
    let by_name = |name: &str| {
        report
            .checks
            .iter()
            .find(|c| c.name == name)
            .unwrap_or_else(|| panic!("missing check {name}: {:?}", report.checks))
    };
    let tool = by_name("7z availability");
    assert_eq!(tool.status, CheckStatus::Fail);
    assert!(
        tool.message.contains("GAMEUP_7Z") && tool.message.contains("not found"),
        "{}",
        tool.message
    );
    let rar = by_name("RAR support");
    assert_eq!(rar.status, CheckStatus::Fail);
    assert!(rar.message.contains("7z"), "{}", rar.message);
    let permissions = by_name("permissions");
    assert_eq!(permissions.status, CheckStatus::Fail);
    assert!(
        permissions.message.contains("not a directory"),
        "{}",
        permissions.message
    );
    let archive = by_name("archive readability");
    assert_eq!(archive.status, CheckStatus::Fail);
    assert!(
        archive.message.contains("cannot read archive"),
        "{}",
        archive.message
    );
    let network = by_name("network/port");
    assert_eq!(network.status, CheckStatus::Fail);
    assert!(
        network.message.contains(&occupied_port.to_string())
            && network.message.contains("in use"),
        "{}",
        network.message
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn doctor_archive_check_rejects_corrupt_zip() {
    let dir = temp_dir("corrupt");
    let archive = dir.join("broken.zip");
    std::fs::write(&archive, b"PK\x03\x04this is not a complete zip").unwrap();
    let options = DoctorOptions {
        archive: Some(archive),
        ..passing_options(&dir)
    };
    let report = doctor::run_doctor(&options);
    let check = report
        .checks
        .iter()
        .find(|c| c.name == "archive readability")
        .unwrap();
    assert_eq!(check.status, CheckStatus::Fail, "{check:?}");
    assert!(
        check.message.contains("not a valid zip")
            || check.message.contains("cannot read archive"),
        "{}",
        check.message
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn cli_operation_log_is_opt_in_and_records_phases_without_secrets() {
    let dir = temp_dir("log");
    let archive = dir.join("app.zip");
    build_zip(
        &archive,
        &[("App/a.txt", b"new alpha"), ("App/b.txt", b"beta")],
    );
    let target = dir.join("target");
    std::fs::create_dir_all(&target).unwrap();
    std::fs::write(target.join("a.txt"), b"old alpha").unwrap();
    std::fs::write(target.join("orphan.txt"), b"remove me").unwrap();

    let bin = env!("CARGO_BIN_EXE_gameup");
    let config_home = dir.join("xdg-config");
    let cache_home = dir.join("xdg-cache");

    // Default run: no log file is created.
    let out = Command::new(bin)
        .args(["plan", "--archive"])
        .arg(&archive)
        .args(["--target-dir"])
        .arg(&target)
        .env("XDG_CONFIG_HOME", &config_home)
        .env("XDG_CACHE_HOME", &cache_home)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(
        !config_home.exists() && !cache_home.exists(),
        "default plan must not create cache/config logs"
    );

    // Opt-in log records operation phases and result counts.
    let log_path = dir.join("logs/operation.log");
    let out = Command::new(bin)
        .arg("--log")
        .arg(&log_path)
        .args(["update", "--archive"])
        .arg(&archive)
        .args(["--target-dir"])
        .arg(&target)
        .args(["--prefix", "App/", "--confirm-delete"])
        .env("XDG_CONFIG_HOME", &config_home)
        .env("XDG_CACHE_HOME", &cache_home)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let log = std::fs::read_to_string(&log_path).unwrap();
    assert!(log.contains("PHASE"), "{log}");
    assert!(log.contains("PLAN"), "{log}");
    assert!(log.contains("COMPLETE"), "{log}");
    assert!(
        !log.contains("gameup://") && !log.contains("magnet:") && !log.contains("password"),
        "log must not contain secrets or raw source URIs:\n{log}"
    );

    // Doctor also writes no log by default and exits nonzero on a failed check.
    let before: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .flatten()
        .map(|e| e.file_name())
        .collect();
    let out = Command::new(bin)
        .current_dir(&dir)
        .args(["doctor", "--target-dir"])
        .arg(&target)
        .env("XDG_CONFIG_HOME", &config_home)
        .env("XDG_CACHE_HOME", &cache_home)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let doctor_stdout = String::from_utf8_lossy(&out.stdout);
    assert!(doctor_stdout.contains("PASS"), "{doctor_stdout}");
    assert!(!config_home.exists() && !cache_home.exists());
    let after: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .flatten()
        .map(|e| e.file_name())
        .collect();
    assert_eq!(before, after, "doctor created unexpected files");

    let bad_out = Command::new(bin)
        .current_dir(&dir)
        .args(["doctor", "--seven-zip"])
        .arg(dir.join("no-such-7z"))
        .args(["--target-dir"])
        .arg(&target)
        .env("XDG_CONFIG_HOME", &config_home)
        .env("XDG_CACHE_HOME", &cache_home)
        .output()
        .unwrap();
    assert!(
        !bad_out.status.success(),
        "doctor with a missing 7z must exit nonzero"
    );
    let bad_stdout = String::from_utf8_lossy(&bad_out.stdout);
    assert!(bad_stdout.contains("FAIL"), "{bad_stdout}");
    assert!(bad_stdout.contains("7z availability"), "{bad_stdout}");

    // Failed operations log an error without leaking raw source URIs/secrets.
    let err_log = dir.join("logs/error.log");
    let failed = Command::new(bin)
        .current_dir(&dir)
        .arg("--log")
        .arg(&err_log)
        .args(["plan", "--torrent", "magnet:?xt=urn:btih:secret_token"])
        .args(["--target-dir"])
        .arg(&target)
        .env("XDG_CONFIG_HOME", &config_home)
        .env("XDG_CACHE_HOME", &cache_home)
        .output()
        .unwrap();
    assert!(!failed.status.success());
    let err_log_text = std::fs::read_to_string(&err_log).unwrap();
    assert!(err_log_text.contains("ERROR"), "{err_log_text}");
    assert!(
        !err_log_text.contains("secret_token")
            && !err_log_text.contains("magnet:")
            && !err_log_text.contains("gameup://"),
        "log leaked source secret/URI:\n{err_log_text}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}
