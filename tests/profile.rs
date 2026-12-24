//! Profiles/library persistence and path validation (SPEC C15 / T11).

use gameup::profile::{
    Profile, ProfileError, ProfileOptions, ProfileStore, SourceDescriptor,
};
use std::path::{Path, PathBuf};
use std::process::Command;

fn temp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "gameup-profile-test-{}-{tag}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn sample_profile(name: &str, archive: &Path, target: &Path) -> Profile {
    Profile {
        name: name.to_string(),
        target_dir: target.to_path_buf(),
        source: SourceDescriptor::Archive(archive.to_path_buf()),
        prefix: Some("App/".to_string()),
        options: ProfileOptions {
            force_reinstall: true,
            manifest: true,
            history: true,
            delete_orphans: false,
            low_space: true,
            dht: true,
            lsd: true,
            peers: vec!["127.0.0.1:6881".into(), "10.0.0.2:7000".into()],
            download_limit_kib: 123,
            upload_limit_kib: 456,
            max_connections: 7,
            listen_port: 6889,
            include_filters: vec![],
            exclude_filters: vec![],
        },
    }
}

fn build_zip(path: &Path, files: &[(&str, &[u8])]) {
    let file = std::fs::File::create(path).unwrap();
    let mut writer = zip::ZipWriter::new(file);
    for (name, data) in files {
        let opts = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated);
        writer.start_file(*name, opts).unwrap();
        use std::io::Write;
        writer.write_all(data).unwrap();
    }
    writer.finish().unwrap();
}

#[test]
fn profile_store_round_trips_all_fields_and_variants() {
    let dir = temp_dir("roundtrip");
    let store_path = dir.join("profiles.json");

    let missing = ProfileStore::load_optional(&store_path).unwrap();
    assert!(missing.profiles().is_empty());
    assert!(!store_path.exists());

    let target = dir.join("target");
    let archive = dir.join("app.zip");
    let mut store = ProfileStore::default();
    store
        .upsert(sample_profile("main", &archive, &target))
        .unwrap();
    store
        .upsert(Profile {
            name: "torrent".into(),
            target_dir: target.clone(),
            source: SourceDescriptor::Torrent("magnet:?xt=urn:btih:abc".into()),
            prefix: None,
            options: ProfileOptions::default(),
        })
        .unwrap();
    let share_code = gameup::share::ShareCode::new(
        "pack",
        "0123456789abcdef0123456789abcdef01234567",
        "127.0.0.1:6881",
        "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff",
    )
    .unwrap()
    .encode();
    store
        .upsert(Profile {
            name: "share".into(),
            target_dir: target.clone(),
            source: SourceDescriptor::ShareCode(share_code.clone()),
            prefix: Some("Sub/".into()),
            options: ProfileOptions {
                manifest: true,
                history: true,
                lsd: true,
                ..ProfileOptions::default()
            },
        })
        .unwrap();
    store.save(&store_path).unwrap();

    let loaded = ProfileStore::load(&store_path).unwrap();
    assert_eq!(loaded, store);
    assert_eq!(loaded.profiles().len(), 3);
    let main = loaded.get("main").unwrap();
    assert_eq!(main.source, SourceDescriptor::Archive(archive));
    assert_eq!(main.target_dir, target);
    assert_eq!(main.prefix.as_deref(), Some("App/"));
    assert_eq!(
        main.options,
        ProfileOptions {
            force_reinstall: true,
            manifest: true,
            history: true,
            delete_orphans: false,
            low_space: true,
            dht: true,
            lsd: true,
            peers: vec!["127.0.0.1:6881".into(), "10.0.0.2:7000".into()],
            download_limit_kib: 123,
            upload_limit_kib: 456,
            max_connections: 7,
            listen_port: 6889,
            include_filters: vec![],
            exclude_filters: vec![],
        }
    );
    assert_eq!(
        loaded.get("torrent").unwrap().source,
        SourceDescriptor::Torrent("magnet:?xt=urn:btih:abc".into())
    );
    assert_eq!(
        loaded.get("share").unwrap().source,
        SourceDescriptor::ShareCode(share_code)
    );
    assert!(loaded.get("share").unwrap().options.delete_orphans);

    // Upsert replaces an existing profile with the same name in place.
    let mut updated = loaded.clone();
    updated
        .upsert(Profile {
            name: "main".into(),
            prefix: Some("Other/".into()),
            ..sample_profile("unused", &dir.join("b.zip"), &target)
        })
        .unwrap();
    assert_eq!(updated.profiles().len(), 3);
    assert_eq!(updated.get("main").unwrap().prefix.as_deref(), Some("Other/"));

    let removed = updated.remove("torrent").unwrap();
    assert_eq!(removed.name, "torrent");
    assert!(updated.get("torrent").is_none());
    assert!(matches!(
        updated.remove("torrent"),
        Err(ProfileError::NotFound { .. })
    ));

    let bad = dir.join("bad.json");
    std::fs::write(&bad, b"not json").unwrap();
    assert!(matches!(
        ProfileStore::load(&bad),
        Err(ProfileError::Json(_))
    ));

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn profile_options_default_enables_orphan_deletion_and_old_json_loads() {
    assert!(ProfileOptions::default().delete_orphans);

    let dir = temp_dir("legacy-options");
    let path = dir.join("profiles.json");
    std::fs::write(
        &path,
        r#"{
            "profiles": [{
                "name": "legacy",
                "target_dir": "/tmp/target",
                "source": {"Archive": "/tmp/app.zip"},
                "prefix": null
            }]
        }"#,
    )
    .unwrap();
    let store = ProfileStore::load(&path).unwrap();
    let legacy = store.get("legacy").unwrap();
    assert_eq!(legacy.options, ProfileOptions::default());
    assert!(legacy.options.delete_orphans);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn invalid_and_missing_paths_are_reported_safely() {
    let dir = temp_dir("paths");
    let archive = dir.join("app.zip");
    std::fs::write(&archive, b"zip").unwrap();
    let target = dir.join("target");
    std::fs::create_dir_all(&target).unwrap();
    let file = dir.join("plain.txt");
    std::fs::write(&file, b"not a dir").unwrap();

    let ok = sample_profile("ok", &archive, &target);
    assert!(ok.validate().is_ok());
    assert!(ok.check_paths().is_ok());

    let mut empty_name = ok.clone();
    empty_name.name = "  ".into();
    assert!(matches!(
        empty_name.validate(),
        Err(ProfileError::Invalid(_))
    ));

    let mut empty_source = ok.clone();
    empty_source.source = SourceDescriptor::Torrent("  ".into());
    assert!(matches!(
        empty_source.validate(),
        Err(ProfileError::Invalid(_))
    ));

    let missing_archive = sample_profile("missing-archive", &dir.join("gone.zip"), &target);
    let err = missing_archive.check_paths().unwrap_err().to_string();
    assert!(
        err.contains("does not exist") && err.contains("gone.zip"),
        "missing archive message: {err}"
    );

    let missing_target = sample_profile("missing-target", &archive, &dir.join("gone-target"));
    let err = missing_target.check_paths().unwrap_err().to_string();
    assert!(
        err.contains("does not exist") && err.contains("gone-target"),
        "missing target message: {err}"
    );

    let file_target = sample_profile("file-target", &archive, &file);
    let err = file_target.check_paths().unwrap_err().to_string();
    assert!(err.contains("not a directory"), "target message: {err}");

    let mut archive_dir = ok.clone();
    archive_dir.source = SourceDescriptor::Archive(target.clone());
    let err = archive_dir.check_paths().unwrap_err().to_string();
    assert!(err.contains("not a file"), "source message: {err}");

    let mut bad_share = ok.clone();
    bad_share.source = SourceDescriptor::ShareCode("not-a-share-code".into());
    let err = bad_share.check_paths().unwrap_err().to_string();
    assert!(
        err.contains("share code") || err.contains("invalid"),
        "share code message: {err}"
    );

    let mut http_torrent = ok.clone();
    http_torrent.source = SourceDescriptor::Torrent("https://example.com/a.torrent".into());
    let err = http_torrent.check_paths().unwrap_err().to_string();
    assert!(err.contains("torrent"), "torrent message: {err}");

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn cli_profile_save_list_and_run_use_persisted_fields() {
    let dir = temp_dir("cli");
    let config = dir.join("config");
    let archive = dir.join("app.zip");
    build_zip(&archive, &[("App/a.txt", b"alpha"), ("App/b.txt", b"beta")]);
    let target = dir.join("target");
    std::fs::create_dir_all(&target).unwrap();
    let bin = env!("CARGO_BIN_EXE_gameup");

    let out = Command::new(bin)
        .env("XDG_CONFIG_HOME", &config)
        .args([
            "profile",
            "save",
            "demo",
            "--target-dir",
            target.to_str().unwrap(),
            "--archive",
            archive.to_str().unwrap(),
            "--prefix",
            "App/",
            "--manifest",
            "--peer",
            "127.0.0.1:6881",
            "--peer",
            "10.0.0.2:7000",
            "--download-limit",
            "12",
            "--upload-limit",
            "34",
            "--max-connections",
            "5",
            "--listen-port",
            "6889",
        ])
        .output()
        .expect("run gameup profile save");
    assert!(
        out.status.success(),
        "save failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );

    let store_path = config.join("gameup").join("profiles.json");
    let store = ProfileStore::load(&store_path).unwrap();
    let demo = store.get("demo").unwrap();
    assert_eq!(demo.source, SourceDescriptor::Archive(archive.clone()));
    assert_eq!(demo.target_dir, target);
    assert_eq!(demo.prefix.as_deref(), Some("App/"));
    assert!(demo.options.manifest);
    assert_eq!(
        demo.options.peers,
        vec!["127.0.0.1:6881".to_string(), "10.0.0.2:7000".to_string()]
    );
    assert_eq!(demo.options.download_limit_kib, 12);
    assert_eq!(demo.options.upload_limit_kib, 34);
    assert_eq!(demo.options.max_connections, 5);
    assert_eq!(demo.options.listen_port, 6889);

    let list = Command::new(bin)
        .env("XDG_CONFIG_HOME", &config)
        .args(["profile", "list"])
        .output()
        .expect("run gameup profile list");
    assert!(list.status.success());
    let list_text = String::from_utf8_lossy(&list.stdout);
    assert!(list_text.contains("demo"), "list output: {list_text}");
    assert!(
        list_text.contains(archive.to_str().unwrap()),
        "list shows source: {list_text}"
    );

    let plan = Command::new(bin)
        .env("XDG_CONFIG_HOME", &config)
        .args(["profile", "plan", "demo"])
        .output()
        .expect("run gameup profile plan");
    assert!(
        plan.status.success(),
        "profile plan failed: {}",
        String::from_utf8_lossy(&plan.stderr)
    );
    let plan_text = String::from_utf8_lossy(&plan.stdout);
    assert!(plan_text.contains("a.txt"), "plan output: {plan_text}");
    assert!(plan_text.contains("b.txt"), "plan output: {plan_text}");

    let update = Command::new(bin)
        .env("XDG_CONFIG_HOME", &config)
        .args(["profile", "update", "demo"])
        .output()
        .expect("run gameup profile update");
    assert!(
        update.status.success(),
        "profile update failed: {}",
        String::from_utf8_lossy(&update.stderr)
    );
    assert_eq!(std::fs::read(target.join("a.txt")).unwrap(), b"alpha");
    assert_eq!(std::fs::read(target.join("b.txt")).unwrap(), b"beta");

    let verify = Command::new(bin)
        .env("XDG_CONFIG_HOME", &config)
        .args(["profile", "verify", "demo"])
        .output()
        .expect("run gameup profile verify");
    assert!(
        verify.status.success(),
        "profile verify failed: {}",
        String::from_utf8_lossy(&verify.stderr)
    );

    // A profile whose source/target disappeared fails with a readable message.
    let missing_target = dir.join("after-remove");
    let save_missing = Command::new(bin)
        .env("XDG_CONFIG_HOME", &config)
        .args([
            "profile",
            "save",
            "broken",
            "--target-dir",
            missing_target.to_str().unwrap(),
            "--archive",
            archive.to_str().unwrap(),
        ])
        .output()
        .expect("run gameup profile save broken");
    assert!(
        save_missing.status.success(),
        "saving a profile with a not-yet-existing target is allowed: {}",
        String::from_utf8_lossy(&save_missing.stderr)
    );
    let broken = Command::new(bin)
        .env("XDG_CONFIG_HOME", &config)
        .args(["profile", "plan", "broken"])
        .output()
        .expect("run gameup profile plan broken");
    assert!(!broken.status.success());
    let stderr = String::from_utf8_lossy(&broken.stderr);
    assert!(
        stderr.contains("does not exist") && stderr.contains("after-remove"),
        "broken profile error: {stderr}"
    );

    let _ = std::fs::remove_dir_all(&dir);
}
