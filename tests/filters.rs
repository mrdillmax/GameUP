use gameup::diff::DeletionOptions;
use gameup::filter::{FilterOptions, PARTIAL_WARNING};
use gameup::reinstall::{self, ReinstallOptions};
use gameup::updater::{self, Progress, SelectiveOptions};
use gameup::verify;
use std::fs::File;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;

fn temp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("gameup-filters-{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn build_zip(path: &Path, files: &[(&str, &[u8])]) {
    build_zip_with_dirs(path, files, &[]);
}

fn build_zip_with_dirs(path: &Path, files: &[(&str, &[u8])], dirs: &[&str]) {
    let file = File::create(path).unwrap();
    let mut writer = zip::ZipWriter::new(file);
    for dir in dirs {
        let opts = zip::write::SimpleFileOptions::default();
        writer.add_directory(*dir, opts).unwrap();
    }
    for (name, data) in files {
        let opts = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated);
        writer.start_file(*name, opts).unwrap();
        writer.write_all(data).unwrap();
    }
    writer.finish().unwrap();
}

fn write_file(root: &Path, rel: &str, data: &[u8]) {
    let path = root.join(rel);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).unwrap();
    }
    std::fs::write(path, data).unwrap();
}

fn filters(include: &[&str], exclude: &[&str]) -> FilterOptions {
    FilterOptions {
        include: include.iter().map(|s| s.to_string()).collect(),
        exclude: exclude.iter().map(|s| s.to_string()).collect(),
    }
}

fn seven_zip_available() -> bool {
    let tool = std::env::var_os("GAMEUP_7Z").unwrap_or_else(|| "7z".into());
    Command::new(tool).output().is_ok()
}

#[test]
fn selective_update_applies_filters_and_keeps_filtered_local_files() {
    let dir = temp_dir("selective");
    let archive = dir.join("game.zip");
    build_zip(
        &archive,
        &[
            ("Game/keep.txt", b"new-keep"),
            ("Game/sub/keep.txt", b"new-sub-keep"),
            ("Game/skip.bin", b"NEW-SKIP"),
            ("Game/sub/skip.log", b"new-log"),
            ("Game/only-in-archive.bin", b"new-only"),
        ],
    );
    let target = dir.join("installed");
    write_file(&target, "keep.txt", b"old-keep");
    write_file(&target, "sub/keep.txt", b"old-sub");
    write_file(&target, "skip.bin", b"LOCAL-SKIP");
    write_file(&target, "sub/skip.log", b"LOCAL-LOG");
    write_file(&target, "orphan.dat", b"orphan");

    let opts = SelectiveOptions {
        filters: filters(&["**/*.txt"], &[]),
        deletion: DeletionOptions {
            confirm_delete: true,
            ..Default::default()
        },
        use_manifest: true,
        ..Default::default()
    };
    let report = updater::selective_update_from_archive(
        &archive,
        &target,
        &opts,
        &Progress::silent(),
    )
    .unwrap();

    assert_eq!(report.files_written, 2);
    assert_eq!(
        report
            .plan
            .changed
            .iter()
            .map(|c| c.path.clone())
            .collect::<Vec<_>>(),
        vec![PathBuf::from("keep.txt"), PathBuf::from("sub/keep.txt")]
    );
    assert_eq!(report.plan.filters, filters(&["**/*.txt"], &[]));
    assert_eq!(report.plan.skipped_count, 3);
    assert_eq!(
        report.plan.delete_files,
        vec![PathBuf::from("orphan.dat")],
        "filtered-out archive entries must not be treated as orphans"
    );
    assert_eq!(std::fs::read(target.join("keep.txt")).unwrap(), b"new-keep");
    assert_eq!(
        std::fs::read(target.join("sub/keep.txt")).unwrap(),
        b"new-sub-keep"
    );
    assert_eq!(
        std::fs::read(target.join("skip.bin")).unwrap(),
        b"LOCAL-SKIP"
    );
    assert_eq!(
        std::fs::read(target.join("sub/skip.log")).unwrap(),
        b"LOCAL-LOG"
    );
    assert!(!target.join("only-in-archive.bin").exists());
    assert!(!target.join("orphan.dat").exists());

    let manifest = gameup::manifest::InstallManifest::load(&target)
        .unwrap()
        .expect("manifest enabled");
    assert!(manifest.entries.contains_key(Path::new("keep.txt")));
    assert!(!manifest.entries.contains_key(Path::new("skip.bin")));
    assert!(!manifest.entries.contains_key(Path::new("sub/skip.log")));

    // Verify uses the same effective filter: excluded local differences are
    // not reported, while an unfiltered verify still sees them.
    let verify_report = verify::verify_local_archive(
        &archive,
        &target,
        &opts,
        &ReinstallOptions::default(),
        &Progress::silent(),
    )
    .unwrap();
    assert!(verify_report.is_clean(), "{verify_report:?}");
    let unfiltered = verify::verify_local_archive(
        &archive,
        &target,
        &SelectiveOptions::default(),
        &ReinstallOptions::default(),
        &Progress::silent(),
    )
    .unwrap();
    assert!(
        unfiltered
            .problems
            .iter()
            .any(|p| p.path() == Path::new("skip.bin"))
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn default_filter_behavior_is_unchanged_and_exclude_wins_over_include() {
    let dir = temp_dir("default-and-exclude");
    let archive = dir.join("game.zip");
    build_zip(
        &archive,
        &[
            ("a.txt", b"new-a"),
            ("sub/b.txt", b"new-b"),
            ("keep.txt", b"new-keep"),
        ],
    );
    let target = dir.join("installed");
    write_file(&target, "a.txt", b"old-a");
    write_file(&target, "sub/b.txt", b"old-b");
    write_file(&target, "keep.txt", b"old-keep");

    let default_plan = updater::plan_from_local_archive(
        &archive,
        &target,
        &SelectiveOptions::default(),
        &Progress::silent(),
    )
    .unwrap();
    assert!(!default_plan.plan.filters.is_active());
    assert_eq!(default_plan.plan.changed.len(), 3);

    let opts = SelectiveOptions {
        filters: filters(&["**/*.txt"], &["sub/**", "keep.txt"]),
        ..Default::default()
    };
    let plan = updater::plan_from_local_archive(&archive, &target, &opts, &Progress::silent())
        .unwrap();
    assert_eq!(
        plan.plan
            .changed
            .iter()
            .map(|c| c.path.clone())
            .collect::<Vec<_>>(),
        vec![PathBuf::from("a.txt")],
        "exclude wins over include"
    );
    assert_eq!(plan.plan.filters, filters(&["**/*.txt"], &["sub/**", "keep.txt"]));

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn cli_plan_shows_effective_filter_and_partial_install_warning() {
    let dir = temp_dir("cli-plan");
    let archive = dir.join("game.zip");
    build_zip(
        &archive,
        &[("a.txt", b"new-a"), ("b.bin", b"new-b")],
    );
    let target = dir.join("installed");
    write_file(&target, "a.txt", b"old-a");
    write_file(&target, "b.bin", b"old-b");

    let bin = env!("CARGO_BIN_EXE_gameup");
    let out = Command::new(bin)
        .args([
            "plan",
            "--archive",
            archive.to_str().unwrap(),
            "--target-dir",
            target.to_str().unwrap(),
            "--include",
            "**/*.txt",
            "--exclude",
            "*.bin",
        ])
        .output()
        .unwrap();
    assert!(out.status.success(), "stderr: {}", String::from_utf8_lossy(&out.stderr));
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        stdout.contains("Filters: include: **/*.txt; exclude: *.bin"),
        "stdout:\n{stdout}"
    );
    assert!(stdout.contains(PARTIAL_WARNING), "stdout:\n{stdout}");
    assert!(stdout.contains("a.txt"));
    assert!(!stdout.contains("  MODIFIED b.bin"), "stdout:\n{stdout}");

    let bad = Command::new(bin)
        .args([
            "plan",
            "--archive",
            archive.to_str().unwrap(),
            "--target-dir",
            target.to_str().unwrap(),
            "--include",
            "/absolute",
        ])
        .output()
        .unwrap();
    assert!(!bad.status.success());
    assert!(String::from_utf8_lossy(&bad.stderr).contains("relative path"));
    assert_eq!(std::fs::read(target.join("a.txt")).unwrap(), b"old-a");

    let share_filtered = Command::new(bin)
        .args([
            "plan",
            "--share-code",
            "gameup://share/1/not-a-code",
            "--target-dir",
            target.to_str().unwrap(),
            "--include",
            "**/*.txt",
        ])
        .output()
        .unwrap();
    assert!(!share_filtered.status.success());
    assert!(
        String::from_utf8_lossy(&share_filtered.stderr).contains("not share codes"),
        "stderr: {}",
        String::from_utf8_lossy(&share_filtered.stderr)
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn tui_and_gui_options_edit_filters_and_reach_run_requests() {
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    use gameup::gui::state::{GuiCommand, GuiState};
    use gameup::tui::model::{Command as TuiCommand, Model, OptionRow, Screen};

    let key = |code| KeyEvent::new(code, KeyModifiers::NONE);
    let type_text = |model: &mut Model, text: &str| {
        for ch in text.chars() {
            model.handle_key(KeyEvent::new(KeyCode::Char(ch), KeyModifiers::NONE));
        }
    };

    let mut model = Model::new();
    model.handle_key(key(KeyCode::Enter)); // Main -> Source
    type_text(&mut model, "game.zip");
    model.handle_key(key(KeyCode::Enter)); // -> Target
    type_text(&mut model, "/tmp/target");
    model.handle_key(key(KeyCode::Enter)); // -> Prefix
    model.handle_key(key(KeyCode::Enter)); // -> Options
    assert_eq!(model.screen(), Screen::Options);
    for _ in 0..5 {
        model.handle_key(key(KeyCode::Down)); // IncludeFilters
    }
    type_text(&mut model, "**/*.txt *.cfg");
    model.handle_key(key(KeyCode::Down)); // ExcludeFilters
    type_text(&mut model, "**/debug/**");
    match model.handle_key(key(KeyCode::Enter)) {
        Some(TuiCommand::Plan(req)) => {
            assert_eq!(req.include_filters, vec!["**/*.txt", "*.cfg"]);
            assert_eq!(req.exclude_filters, vec!["**/debug/**"]);
        }
        other => panic!("expected TUI Plan command, got {other:?}"),
    }

    // Switching to share code clears filters because share codes have no
    // archive entries to filter and hide those rows.
    let mut model = Model::new();
    model.handle_key(key(KeyCode::Enter)); // Source
    type_text(&mut model, "game.zip");
    model.handle_key(key(KeyCode::Enter)); // Target
    type_text(&mut model, "/tmp/target");
    model.handle_key(key(KeyCode::Enter)); // Prefix
    model.handle_key(key(KeyCode::Enter)); // Options
    for _ in 0..5 {
        model.handle_key(key(KeyCode::Down)); // IncludeFilters
    }
    type_text(&mut model, "**/*.txt");
    model.handle_key(key(KeyCode::Esc)); // Prefix
    model.handle_key(key(KeyCode::Esc)); // Target
    model.handle_key(key(KeyCode::Esc)); // Source
    model.handle_key(key(KeyCode::Tab)); // Torrent
    model.handle_key(key(KeyCode::Tab)); // ShareCode
    model.handle_key(key(KeyCode::Tab)); // Archive (filters were cleared)
    model.handle_key(key(KeyCode::Enter)); // Target
    model.handle_key(key(KeyCode::Enter)); // Prefix
    model.handle_key(key(KeyCode::Enter)); // Options
    assert_eq!(model.option_text(OptionRow::IncludeFilters), "");

    let mut gui = GuiState::new();
    gui.select(0);
    gui.activate();
    gui.set_source_text("game.zip");
    gui.set_target_text("/tmp/target");
    gui.options_mut().include_filters_text = "**/*.txt *.cfg".into();
    gui.options_mut().exclude_filters_text = "**/debug/**".into();
    gui.open_options();
    match gui.request_plan() {
        Some(GuiCommand::Plan(req)) => {
            assert_eq!(req.include_filters, vec!["**/*.txt", "*.cfg"]);
            assert_eq!(req.exclude_filters, vec!["**/debug/**"]);
        }
        other => panic!("expected GUI Plan command, got {other:?}"),
    }
}

#[test]
fn profile_store_round_trips_filters_and_validates_share_code() {
    use gameup::filter::FilterOptions;
    use gameup::profile::{Profile, ProfileError, ProfileOptions, ProfileStore, SourceDescriptor};

    let filters = FilterOptions {
        include: vec!["**/*.txt".into()],
        exclude: vec!["*.bin".into()],
    };
    let profile = Profile {
        name: "filtered".into(),
        target_dir: "/tmp/target".into(),
        source: SourceDescriptor::Archive("/tmp/game.zip".into()),
        prefix: None,
        options: ProfileOptions {
            include_filters: filters.include.clone(),
            exclude_filters: filters.exclude.clone(),
            ..Default::default()
        },
    };
    let dir = temp_dir("profile");
    let path = dir.join("profiles.json");
    let mut store = ProfileStore::default();
    store.upsert(profile.clone()).unwrap();
    store.save(&path).unwrap();
    let loaded = ProfileStore::load(&path).unwrap();
    let loaded = loaded.get("filtered").unwrap();
    assert_eq!(loaded.options.include_filters, filters.include);
    assert_eq!(loaded.options.exclude_filters, filters.exclude);

    let mut bad = profile.clone();
    bad.name = "share-filter".into();
    bad.source = SourceDescriptor::ShareCode("gameup://share/1/not-a-code".into());
    bad.options.exclude_filters = vec!["*.bin".into()];
    assert!(matches!(
        ProfileStore::default().upsert(bad),
        Err(ProfileError::Invalid(_))
    ));

    let mut bad_pattern = profile;
    bad_pattern.name = "bad-filter".into();
    bad_pattern.options.include_filters = vec!["../escape".into()];
    assert!(matches!(
        ProfileStore::default().upsert(bad_pattern),
        Err(ProfileError::Invalid(_))
    ));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn tui_and_gui_profile_filters_reach_run_requests() {
    use gameup::flow::Action;
    use gameup::gui::state::{GuiCommand, GuiState};
    use gameup::profile::{Profile, ProfileOptions, SourceDescriptor};
    use gameup::tui::model::{Command as TuiCommand, Model, Screen};
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

    let profile = Profile {
        name: "filtered".into(),
        target_dir: "/tmp/target".into(),
        source: SourceDescriptor::Archive("/tmp/game.zip".into()),
        prefix: None,
        options: ProfileOptions {
            include_filters: vec!["**/*.txt".into()],
            exclude_filters: vec!["**/debug/**".into()],
            ..Default::default()
        },
    };

    let mut model = Model::new();
    model.apply_profile_loaded(&profile, Action::Update);
    assert_eq!(model.screen(), Screen::Options);
    let cmd = model.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
    match cmd {
        Some(TuiCommand::Plan(req)) => {
            assert_eq!(req.include_filters, vec!["**/*.txt".to_string()]);
            assert_eq!(req.exclude_filters, vec!["**/debug/**".to_string()]);
            let selective = gameup::flow::selective_options(&req);
            assert_eq!(selective.filters.include, req.include_filters);
            assert_eq!(selective.filters.exclude, req.exclude_filters);
        }
        other => panic!("expected TUI Plan command, got {other:?}"),
    }

    let mut gui = GuiState::new();
    gui.apply_profile_loaded(&profile, Action::Update);
    match gui.request_plan() {
        Some(GuiCommand::Plan(req)) => {
            assert_eq!(req.include_filters, vec!["**/*.txt".to_string()]);
            assert_eq!(req.exclude_filters, vec!["**/debug/**".to_string()]);
        }
        other => panic!("expected GUI Plan command, got {other:?}"),
    }
}

#[test]
fn reinstall_installs_only_filtered_entries_and_preserves_excluded_local_files() {
    if !seven_zip_available() {
        eprintln!("skipping: 7z not available");
        return;
    }
    let dir = temp_dir("reinstall");
    let archive = dir.join("game.zip");
    build_zip_with_dirs(
        &archive,
        &[
            ("App/a.txt", b"new-a"),
            ("App/keep.txt", b"archive-keep"),
            ("App/b.bin", b"archive-b"),
        ],
        &["App/empty/"],
    );
    let target = dir.join("installed");
    write_file(&target, "a.txt", b"old-a");
    write_file(&target, "keep.txt", b"LOCAL-KEEP");
    write_file(&target, "b.bin", b"LOCAL-BIN");
    write_file(&target, "orphan.txt", b"orphan");

    let opts = ReinstallOptions {
        include_prefix: None,
        deletion: DeletionOptions {
            confirm_delete: true,
            ..Default::default()
        },
        filters: filters(&["**/*.txt"], &["keep.txt"]),
        ..Default::default()
    };
    let plan = reinstall::plan_reinstall(&archive, &target, &opts).unwrap();
    assert_eq!(plan.plan.detected_prefix.as_deref(), Some("App/"));
    assert_eq!(plan.plan.filters, filters(&["**/*.txt"], &["keep.txt"]));
    assert_eq!(
        plan.plan.delete_files,
        vec![PathBuf::from("orphan.txt")],
        "excluded archive entries must not become deletion targets"
    );
    assert_eq!(
        plan.plan
            .changed
            .iter()
            .map(|c| c.path.clone())
            .collect::<Vec<_>>(),
        vec![PathBuf::from("a.txt")]
    );

    let report = reinstall::reinstall_archive(&archive, &target, &opts, &Progress::silent()).unwrap();
    assert_eq!(report.extracted_entries, 4);
    assert_eq!(std::fs::read(target.join("a.txt")).unwrap(), b"new-a");
    assert!(
        !target.join("empty").exists(),
        "excluded archive directories must not be installed"
    );
    assert_eq!(
        std::fs::read(target.join("keep.txt")).unwrap(),
        b"LOCAL-KEEP",
        "excluded local file must survive the staging swap"
    );
    assert_eq!(
        std::fs::read(target.join("b.bin")).unwrap(),
        b"LOCAL-BIN"
    );
    assert!(
        !target.join("orphan.txt").exists(),
        "unrelated local orphan is still deleted after confirmation"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn reinstall_filter_keeps_allowed_empty_dirs_and_reports_preserved_files() {
    if !seven_zip_available() {
        eprintln!("skipping: 7z not available");
        return;
    }
    let dir = temp_dir("reinstall-dirs-and-report");
    let archive = dir.join("game.zip");
    build_zip_with_dirs(
        &archive,
        &[
            ("App/a.txt", b"new-a"),
            ("App/keep.bin", b"archive-keep"),
            ("App/link.bin", b"archive-link"),
            ("App/mixed/skip.bin", b"archive-skip"),
        ],
        &["App/empty/", "App/mixed/"],
    );
    let target = dir.join("installed");
    write_file(&target, "a.txt", b"old-a");
    write_file(&target, "keep.bin", b"LOCAL-KEEP");
    #[cfg(unix)]
    std::os::unix::fs::symlink("keep.bin", target.join("link.bin")).unwrap();

    let opts = ReinstallOptions {
        filters: filters(&[], &["**/*.bin"]),
        ..Default::default()
    };
    let plan = reinstall::plan_reinstall(&archive, &target, &opts).unwrap();
    assert!(plan.filtered_preserved.contains(&PathBuf::from("keep.bin")));
    #[cfg(unix)]
    assert!(plan.filtered_preserved.contains(&PathBuf::from("link.bin")));

    let report = reinstall::reinstall_archive(&archive, &target, &opts, &Progress::silent()).unwrap();
    assert_eq!(std::fs::read(target.join("a.txt")).unwrap(), b"new-a");
    assert_eq!(
        std::fs::read(target.join("keep.bin")).unwrap(),
        b"LOCAL-KEEP"
    );
    assert!(
        target.join("empty").is_dir(),
        "allowed empty directory must survive filtered extraction cleanup"
    );
    assert!(
        target.join("mixed").is_dir(),
        "allowed directory emptied by removing a filtered file must remain"
    );
    assert_eq!(
        std::fs::read_dir(target.join("mixed")).unwrap().count(),
        0
    );
    assert!(report.files_kept.contains(&PathBuf::from("keep.bin")));
    #[cfg(unix)]
    {
        let link = target.join("link.bin");
        let meta = std::fs::symlink_metadata(&link).unwrap();
        assert!(meta.file_type().is_symlink(), "filtered symlink must stay a symlink");
        assert_eq!(std::fs::read_link(&link).unwrap(), PathBuf::from("keep.bin"));
    }

    let verify_opts = SelectiveOptions {
        filters: opts.filters.clone(),
        ..Default::default()
    };
    let verification = verify::verify_local_archive(
        &archive,
        &target,
        &verify_opts,
        &opts,
        &Progress::silent(),
    )
    .unwrap();
    assert!(verification.is_clean(), "{verification:?}");

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn reinstall_low_space_with_filters_preserves_filtered_local_files() {
    if !seven_zip_available() {
        eprintln!("skipping: 7z not available");
        return;
    }
    let dir = temp_dir("reinstall-low-space");
    let archive = dir.join("game.zip");
    build_zip(
        &archive,
        &[("App/a.txt", b"new-a"), ("App/keep.bin", b"archive-keep")],
    );
    let target = dir.join("installed");
    write_file(&target, "a.txt", b"old-a");
    write_file(&target, "keep.bin", b"LOCAL-KEEP");

    let opts = ReinstallOptions {
        filters: filters(&[], &["**/*.bin"]),
        disk: gameup::disk::DiskBudgetOptions {
            low_space_mode: true,
            confirm_low_space_risk: true,
            available_space_override: None,
        },
        ..Default::default()
    };
    let report = reinstall::reinstall_archive(&archive, &target, &opts, &Progress::silent()).unwrap();
    assert_eq!(std::fs::read(target.join("a.txt")).unwrap(), b"new-a");
    assert_eq!(
        std::fs::read(target.join("keep.bin")).unwrap(),
        b"LOCAL-KEEP"
    );
    assert!(report.files_kept.contains(&PathBuf::from("keep.bin")));

    let _ = std::fs::remove_dir_all(&dir);
}
