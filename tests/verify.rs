use gameup::reinstall::ReinstallOptions;
use gameup::updater::{Progress, SelectiveOptions};
use gameup::verify::{self, VerifyProblem};
use std::fs::File;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;

fn temp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("gameup-verify-{}-{tag}", std::process::id()));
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

fn write_file(root: &Path, rel: &str, data: &[u8]) {
    let path = root.join(rel);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).unwrap();
    }
    std::fs::write(path, data).unwrap();
}

#[test]
fn verify_detects_missing_size_crc_and_repairs_only_affected_files() {
    let dir = temp_dir("local");
    let archive = dir.join("app.zip");
    build_zip(
        &archive,
        &[
            ("game/ok.txt", b"good data"),
            ("game/missing.txt", b"will delete"),
            ("game/crc.txt", b"same length A"),
            ("game/size.txt", b"short"),
        ],
    );
    let target = dir.join("target");
    write_file(&target, "ok.txt", b"good data");
    write_file(&target, "crc.txt", b"same length B");
    write_file(&target, "size.txt", b"much longer content");
    write_file(&target, "extra.txt", b"user file");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(
            target.join("ok.txt"),
            std::fs::Permissions::from_mode(0o444),
        )
        .unwrap();
    }

    let progress = Progress::silent();
    let report = verify::verify_local_archive(
        &archive,
        &target,
        &SelectiveOptions::default(),
        &ReinstallOptions::default(),
        &progress,
    )
    .unwrap();
    assert_eq!(report.checked_files, 4);
    assert_eq!(report.problems.len(), 3, "{:?}", report.problems);
    assert!(report.problems.contains(&VerifyProblem::Missing {
        path: PathBuf::from("missing.txt"),
    }));
    assert!(
        report.problems.iter().any(|p| matches!(
            p,
            VerifyProblem::SizeMismatch {
                path,
                expected_size: 5,
                local_size: 19,
            } if path == Path::new("size.txt")
        )),
        "{:?}",
        report.problems
    );
    assert!(
        report.problems.iter().any(|p| matches!(
            p,
            VerifyProblem::CrcMismatch { path, .. } if path == Path::new("crc.txt")
        )),
        "{:?}",
        report.problems
    );
    // The extra user file is not part of verification problems.
    assert!(
        !report
            .problems
            .iter()
            .any(|p| p.path() == Path::new("extra.txt"))
    );

    verify::repair_local_archive(
        &archive,
        &target,
        &SelectiveOptions::default(),
        &ReinstallOptions::default(),
        &progress,
    )
    .unwrap();
    assert_eq!(std::fs::read(target.join("ok.txt")).unwrap(), b"good data");
    assert_eq!(
        std::fs::read(target.join("missing.txt")).unwrap(),
        b"will delete"
    );
    assert_eq!(
        std::fs::read(target.join("crc.txt")).unwrap(),
        b"same length A"
    );
    assert_eq!(std::fs::read(target.join("size.txt")).unwrap(), b"short");
    assert_eq!(
        std::fs::read(target.join("extra.txt")).unwrap(),
        b"user file"
    );

    let after = verify::verify_local_archive(
        &archive,
        &target,
        &SelectiveOptions::default(),
        &ReinstallOptions::default(),
        &progress,
    )
    .unwrap();
    assert!(after.is_clean(), "{:?}", after.problems);
    assert_eq!(after.checked_files, 4);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn cli_verify_reports_problems_and_repair_reaches_clean_target() {
    let dir = temp_dir("cli");
    let archive = dir.join("app.zip");
    build_zip(
        &archive,
        &[
            ("a.txt", b"alpha"),
            ("b.txt", b"bravo"),
            ("c.txt", b"charlie"),
        ],
    );
    let target = dir.join("target");
    write_file(&target, "a.txt", b"alpha");
    // Delete b.txt and corrupt c.txt (same size, CRC differs).
    write_file(&target, "c.txt", b"charlXe");

    let bin = env!("CARGO_BIN_EXE_gameup");
    let out = Command::new(bin)
        .args(["verify", "--archive"])
        .arg(&archive)
        .arg("--target-dir")
        .arg(&target)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "verify failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("2 problem(s)"), "{stdout}");
    assert!(
        stdout.contains("MISSING") && stdout.contains("b.txt"),
        "{stdout}"
    );
    assert!(
        stdout.contains("CRC") && stdout.contains("c.txt"),
        "{stdout}"
    );

    let repair = Command::new(bin)
        .args(["verify", "--repair", "--archive"])
        .arg(&archive)
        .arg("--target-dir")
        .arg(&target)
        .output()
        .unwrap();
    assert!(
        repair.status.success(),
        "repair failed: {}",
        String::from_utf8_lossy(&repair.stderr)
    );
    let repair_out = String::from_utf8_lossy(&repair.stdout);
    assert!(
        repair_out.contains("OK: 3 file(s) verified, target is clean."),
        "{repair_out}"
    );
    assert_eq!(std::fs::read(target.join("b.txt")).unwrap(), b"bravo");
    assert_eq!(std::fs::read(target.join("c.txt")).unwrap(), b"charlie");

    let clean = Command::new(bin)
        .args(["verify", "--archive"])
        .arg(&archive)
        .arg("--target-dir")
        .arg(&target)
        .output()
        .unwrap();
    assert!(clean.status.success());
    let clean_out = String::from_utf8_lossy(&clean.stdout);
    assert!(clean_out.contains("target is clean"), "{clean_out}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn verify_7z_repairs_changed_file_and_preserves_unrelated_files() {
    let seven_zip = std::env::var_os("GAMEUP_7Z").unwrap_or_else(|| std::ffi::OsString::from("7z"));
    if Command::new(&seven_zip).arg("--help").output().is_err() {
        eprintln!("skipping verify 7z test: 7z not found");
        return;
    }
    let dir = temp_dir("7z");
    let src = dir.join("src/Game");
    write_file(&src, "a.txt", b"new alpha");
    write_file(&src, "b.txt", b"bravo");
    let archive = dir.join("game.7z");
    let status = Command::new(&seven_zip)
        .args(["a", "-t7z", "-bd"])
        .arg(&archive)
        .arg(".")
        .current_dir(dir.join("src"))
        .status()
        .unwrap();
    assert!(status.success(), "failed to create 7z archive");

    let target = dir.join("target");
    write_file(&target, "a.txt", b"old alpha");
    write_file(&target, "b.txt", b"bravo");
    write_file(&target, "user-save.dat", b"keep me");
    let progress = Progress::silent();
    let report = verify::verify_local_archive(
        &archive,
        &target,
        &SelectiveOptions::default(),
        &ReinstallOptions::default(),
        &progress,
    )
    .unwrap();
    assert_eq!(report.checked_files, 2);
    assert_eq!(report.problem_count(), 1, "{:?}", report.problems);
    assert_eq!(report.problems[0].path(), Path::new("a.txt"));

    verify::repair_local_archive(
        &archive,
        &target,
        &SelectiveOptions::default(),
        &ReinstallOptions::default(),
        &progress,
    )
    .unwrap();
    assert_eq!(std::fs::read(target.join("a.txt")).unwrap(), b"new alpha");
    assert_eq!(std::fs::read(target.join("b.txt")).unwrap(), b"bravo");
    assert_eq!(
        std::fs::read(target.join("user-save.dat")).unwrap(),
        b"keep me"
    );
    let after = verify::verify_local_archive(
        &archive,
        &target,
        &SelectiveOptions::default(),
        &ReinstallOptions::default(),
        &progress,
    )
    .unwrap();
    assert!(after.is_clean(), "{:?}", after.problems);
    let _ = std::fs::remove_dir_all(&dir);
}
