//! Optional rollback history (SPEC C16): off by default, opt-in snapshots of
//! replaced/deleted files, rollback of a bad update, disk-usage reporting, and
//! cleanup of stored history.

use gameup::history::{self, HistoryMode, HistoryOptions};
use gameup::reinstall::{self, ReinstallOptions};
use gameup::updater::{self, Progress, SelectiveOptions};
use std::fs::File;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;

fn temp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("gameup-history-{}-{tag}", std::process::id()));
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

fn selective_options(history_root: &Path, enabled: bool) -> SelectiveOptions {
    SelectiveOptions {
        deletion: gameup::diff::DeletionOptions {
            confirm_delete: true,
            ..Default::default()
        },
        history: HistoryOptions {
            enabled,
            root: Some(history_root.to_path_buf()),
        },
        ..Default::default()
    }
}

#[test]
fn disabled_history_creates_no_artifacts() {
    let dir = temp_dir("disabled");
    let target = dir.join("target");
    std::fs::create_dir_all(&target).unwrap();
    std::fs::write(target.join("app.bin"), b"old").unwrap();
    let archive = dir.join("app.zip");
    build_zip(&archive, &[("app.bin", b"new")]);
    let history_root = dir.join("history");

    updater::selective_update_from_archive(
        &archive,
        &target,
        &selective_options(&history_root, false),
        &Progress::silent(),
    )
    .unwrap();

    assert_eq!(std::fs::read(target.join("app.bin")).unwrap(), b"new");
    assert!(history::lookup(&history_root, &target).unwrap().is_none());
    assert!(!history_root.exists());

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn enabled_selective_history_restores_replaced_deleted_and_added_files() {
    let dir = temp_dir("selective-rollback");
    let target = dir.join("target");
    std::fs::create_dir_all(target.join("sub")).unwrap();
    std::fs::write(target.join("app.bin"), b"old-app").unwrap();
    std::fs::write(target.join("sub/old.bin"), b"old-nested").unwrap();
    std::fs::write(target.join("user.txt"), b"user-owned").unwrap();
    let archive = dir.join("app.zip");
    build_zip(
        &archive,
        &[
            ("app.bin", b"new-app-bytes"),
            ("sub/new.bin", b"brand-new"),
        ],
    );
    let history_root = dir.join("history");

    let mut cli_options = selective_options(&history_root, true);
    cli_options
        .deletion
        .keep_files
        .insert(PathBuf::from("user.txt"));

    updater::selective_update_from_archive(&archive, &target, &cli_options, &Progress::silent())
        .unwrap();

    assert_eq!(std::fs::read(target.join("app.bin")).unwrap(), b"new-app-bytes");
    assert_eq!(std::fs::read(target.join("sub/new.bin")).unwrap(), b"brand-new");
    assert!(!target.join("sub/old.bin").exists());

    let info = history::lookup(&history_root, &target)
        .unwrap()
        .expect("enabled history must be recorded");
    assert_eq!(info.state.mode, HistoryMode::Selective);
    assert_eq!(
        info.state.files,
        vec![PathBuf::from("app.bin"), PathBuf::from("sub/old.bin")]
    );
    assert!(info.state.added.contains(&PathBuf::from("sub/new.bin")));
    assert!(info.stored_bytes >= (b"old-app".len() + b"old-nested".len()) as u64);
    assert_eq!(history::list(&history_root).unwrap().len(), 1);

    // Simulate discovering the update was bad: roll back to the previous version.
    let report = history::rollback(&history_root, &target).unwrap();
    assert_eq!(report.restored_files, 2);
    assert!(report.removed_added >= 1);
    assert_eq!(std::fs::read(target.join("app.bin")).unwrap(), b"old-app");
    assert_eq!(
        std::fs::read(target.join("sub/old.bin")).unwrap(),
        b"old-nested"
    );
    assert!(!target.join("sub/new.bin").exists());
    assert_eq!(std::fs::read(target.join("user.txt")).unwrap(), b"user-owned");
    assert!(history::lookup(&history_root, &target).unwrap().is_none());

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn enabled_reinstall_history_restores_the_previous_target_tree() {
    let dir = temp_dir("reinstall-rollback");
    let seven_zip = std::env::var_os("GAMEUP_7Z").unwrap_or_else(|| "7z".into());
    if Command::new(&seven_zip).arg("--help").output().is_err() {
        // Documented skip: 7z is optional and the checklist covers it.
        return;
    }
    let src = dir.join("src");
    std::fs::create_dir_all(src.join("App")).unwrap();
    std::fs::write(src.join("App/app.bin"), b"new-version").unwrap();
    let archive = dir.join("app.zip");
    let seven_zip = PathBuf::from(seven_zip);
    let status = Command::new(&seven_zip)
        .args(["a", "-tzip", "-bd"])
        .arg(&archive)
        .arg("App")
        .current_dir(&src)
        .status()
        .unwrap();
    assert!(status.success(), "failed to create ZIP fixture with 7z");

    let target = dir.join("target");
    std::fs::create_dir_all(target.join("old")).unwrap();
    std::fs::write(target.join("old/legacy.bin"), b"legacy-data").unwrap();
    std::fs::write(target.join("app.bin"), b"old-version").unwrap();
    let history_root = dir.join("history");

    let options = ReinstallOptions {
        deletion: gameup::diff::DeletionOptions {
            confirm_delete: true,
            ..Default::default()
        },
        history: HistoryOptions {
            enabled: true,
            root: Some(history_root.clone()),
        },
        ..Default::default()
    };
    reinstall::reinstall_archive(&archive, &target, &options, &Progress::silent()).unwrap();
    assert_eq!(std::fs::read(target.join("app.bin")).unwrap(), b"new-version");
    assert!(!target.join("old/legacy.bin").exists());

    let info = history::lookup(&history_root, &target)
        .unwrap()
        .expect("reinstall history recorded");
    assert_eq!(info.state.mode, HistoryMode::Reinstall);
    assert!(info.stored_bytes >= (b"legacy-data".len() + b"old-version".len()) as u64);

    history::rollback(&history_root, &target).unwrap();
    assert_eq!(std::fs::read(target.join("app.bin")).unwrap(), b"old-version");
    assert_eq!(
        std::fs::read(target.join("old/legacy.bin")).unwrap(),
        b"legacy-data"
    );
    assert!(history::lookup(&history_root, &target).unwrap().is_none());

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn cleanup_removes_history_and_reports_freed_bytes() {
    let dir = temp_dir("cleanup");
    let target = dir.join("target");
    std::fs::create_dir_all(&target).unwrap();
    std::fs::write(target.join("app.bin"), b"old-content").unwrap();
    let archive = dir.join("app.zip");
    build_zip(&archive, &[("app.bin", b"new-content")]);
    let history_root = dir.join("history");

    updater::selective_update_from_archive(
        &archive,
        &target,
        &selective_options(&history_root, true),
        &Progress::silent(),
    )
    .unwrap();
    let info = history::lookup(&history_root, &target).unwrap().unwrap();
    assert!(info.stored_bytes > 0);

    let cleaned = history::cleanup(&history_root, Some(&target)).unwrap();
    assert_eq!(cleaned.removed_entries, 1);
    assert!(cleaned.bytes_freed >= info.stored_bytes);
    assert!(history::lookup(&history_root, &target).unwrap().is_none());

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn plan_exposes_history_cost_and_includes_it_in_the_budget() {
    let dir = temp_dir("plan-cost");
    let target = dir.join("target");
    std::fs::create_dir_all(&target).unwrap();
    let old = vec![b'o'; 4096];
    std::fs::write(target.join("app.bin"), &old).unwrap();
    let archive = dir.join("app.zip");
    build_zip(&archive, &[("app.bin", b"new-app")]);
    let history_root = dir.join("history");

    let disabled = updater::plan_from_local_archive(
        &archive,
        &target,
        &selective_options(&history_root, false),
        &Progress::silent(),
    )
    .unwrap()
    .plan;
    let enabled = updater::plan_from_local_archive(
        &archive,
        &target,
        &selective_options(&history_root, true),
        &Progress::silent(),
    )
    .unwrap()
    .plan;

    assert!(!disabled.history_enabled);
    assert_eq!(disabled.history_bytes, 0);
    assert!(enabled.history_enabled);
    assert_eq!(enabled.history_bytes, old.len() as u64);
    if gameup::disk::same_filesystem(&history_root, &target) {
        assert_eq!(
            enabled.disk_accounting.temporary_peak_bytes,
            disabled.disk_accounting.temporary_peak_bytes + old.len() as u64
        );
    }
    assert!(!history_root.exists(), "planning must not write history");

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn selective_history_backs_up_and_restores_the_manifest() {
    let dir = temp_dir("manifest");
    let target = dir.join("target");
    std::fs::create_dir_all(&target).unwrap();
    std::fs::write(target.join("app.bin"), b"old").unwrap();
    let archive = dir.join("app.zip");
    build_zip(&archive, &[("app.bin", b"new")]);
    let history_root = dir.join("history");

    let mut options = selective_options(&history_root, true);
    options.use_manifest = true;
    updater::selective_update_from_archive(&archive, &target, &options, &Progress::silent())
        .unwrap();
    let manifest = target.join(".gameup-manifest");
    assert!(manifest.is_file(), "manifest written");

    history::rollback(&history_root, &target).unwrap();
    assert!(!manifest.exists(), "rollback removes the newly added manifest");

    // Now start with a manifest and verify rollback restores its old bytes.
    updater::selective_update_from_archive(&archive, &target, &options, &Progress::silent())
        .unwrap();
    let old_manifest = std::fs::read(&manifest).unwrap();
    let archive2 = dir.join("app2.zip");
    build_zip(&archive2, &[("app.bin", b"newer")]);
    updater::selective_update_from_archive(&archive2, &target, &options, &Progress::silent())
        .unwrap();
    history::rollback(&history_root, &target).unwrap();
    assert_eq!(std::fs::read(&manifest).unwrap(), old_manifest);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn rollback_rejects_unsafe_saved_paths_without_touching_outside() {
    let dir = temp_dir("traversal");
    let target = dir.join("target");
    std::fs::create_dir_all(&target).unwrap();
    std::fs::write(target.join("app.bin"), b"old").unwrap();
    let archive = dir.join("app.zip");
    build_zip(&archive, &[("app.bin", b"new")]);
    let history_root = dir.join("history");

    updater::selective_update_from_archive(
        &archive,
        &target,
        &selective_options(&history_root, true),
        &Progress::silent(),
    )
    .unwrap();
    let entry = history::entry_dir(&history_root, &target).unwrap();
    let state_path = entry.join("state.json");
    let mut state: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&state_path).unwrap()).unwrap();
    state["files"] = serde_json::json!(["../outside.txt"]);
    std::fs::write(&state_path, serde_json::to_vec(&state).unwrap()).unwrap();
    let outside = dir.join("outside.txt");
    std::fs::write(&outside, b"must-stay").unwrap();

    let err = history::rollback(&history_root, &target).unwrap_err();
    assert!(matches!(err, history::HistoryError::UnsafePath(_)));
    assert_eq!(std::fs::read(&outside).unwrap(), b"must-stay");

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn cli_history_rollback_and_clear_end_to_end() {
    let dir = temp_dir("cli");
    let target = dir.join("target");
    std::fs::create_dir_all(&target).unwrap();
    std::fs::write(target.join("app.bin"), b"old-cli").unwrap();
    std::fs::write(target.join("orphan.bin"), b"orphan-cli").unwrap();
    let archive = dir.join("app.zip");
    build_zip(&archive, &[("app.bin", b"new-cli")]);

    let cache_home = dir.join("cache");
    let config_home = dir.join("config");
    let bin = env!("CARGO_BIN_EXE_gameup");
    let run = |args: &[&str]| {
        let out = Command::new(bin)
            .args(args)
            .env("XDG_CACHE_HOME", &cache_home)
            .env("XDG_CONFIG_HOME", &config_home)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "gameup {args:?} failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).into_owned()
    };
    let target_s = target.to_string_lossy().into_owned();
    let archive_s = archive.to_string_lossy().into_owned();

    run(&[
        "update",
        "--archive",
        &archive_s,
        "--target-dir",
        &target_s,
        "--confirm-delete",
        "--history",
    ]);
    assert_eq!(std::fs::read(target.join("app.bin")).unwrap(), b"new-cli");
    assert!(!target.join("orphan.bin").exists());

    let listed = run(&["history", "--target-dir", &target_s]);
    assert!(listed.contains("Selective"), "{listed}");
    assert!(listed.contains("bytes stored"), "{listed}");

    let rolled = run(&["rollback", "--target-dir", &target_s]);
    assert!(rolled.contains("Restored"), "{rolled}");
    assert_eq!(std::fs::read(target.join("app.bin")).unwrap(), b"old-cli");
    assert_eq!(
        std::fs::read(target.join("orphan.bin")).unwrap(),
        b"orphan-cli"
    );

    run(&[
        "update",
        "--archive",
        &archive_s,
        "--target-dir",
        &target_s,
        "--confirm-delete",
        "--history",
    ]);
    let cleared = run(&["history", "--target-dir", &target_s, "--clear"]);
    assert!(cleared.contains("Cleared"), "{cleared}");
    let empty = run(&["history", "--target-dir", &target_s]);
    assert!(empty.contains("No rollback history"), "{empty}");

    let _ = std::fs::remove_dir_all(&dir);
}
