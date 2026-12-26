//! Headless tests for the TUI front-end glue (T5 slice 7): the `RunRequest`
//! -> core-options mapping, the install target-directory check, and torrent
//! source resolution. All pure functions, no terminal involved.

use gameup::flow::{
    Action, RunRequest, SourceMode, TargetState, check_target, reinstall_options,
    selective_options, torrent_spec,
};
use gameup::torrent::TorrentSourceSpec;
use std::path::Path;

fn request() -> RunRequest {
    RunRequest {
        action: Action::Update,
        source_mode: SourceMode::Archive,
        source: "game.zip".into(),
        target: "/tmp/target".into(),
        prefix: Some("Game/".into()),
        force_reinstall: false,
        manifest: true,
        history: true,
        delete_orphans: false,
        low_space: true,
        confirm_delete: true,
        keep_files: ["old.bin".into()].into(),
        dht: true,
        lsd: false,
        peers: vec!["127.0.0.1:6881".into()],
        download_limit_kib: 0,
        upload_limit_kib: 0,
        max_connections: 0,
        listen_port: 0,
        include_filters: vec![],
        exclude_filters: vec![],
        expected_sha256: None,
    }
}

#[test]
fn selective_options_map_the_run_request() {
    let opts = selective_options(&request());
    assert_eq!(opts.include_prefix.as_deref(), Some("Game/"));
    assert!(!opts.delete_orphans);
    assert!(opts.deletion.confirm_delete);
    assert!(opts.deletion.keep_files.contains(Path::new("old.bin")));
    assert!(opts.use_manifest);
    assert!(opts.history.enabled);
    // The model only sets low_space after the risk confirmation, so both
    // disk flags derive from it.
    assert!(opts.disk.low_space_mode);
    assert!(opts.disk.confirm_low_space_risk);
    assert_eq!(opts.disk.available_space_override, None);
}

#[test]
fn reinstall_options_map_the_run_request() {
    let opts = reinstall_options(&request());
    assert_eq!(opts.include_prefix.as_deref(), Some("Game/"));
    assert!(opts.deletion.confirm_delete);
    assert!(opts.deletion.keep_files.contains(Path::new("old.bin")));
    assert!(opts.use_manifest);
    assert!(opts.disk.low_space_mode);
    assert!(opts.disk.confirm_low_space_risk);
    assert_eq!(opts.disk.available_space_override, None);
}

#[test]
fn target_check_classifies_the_install_directory() {
    let dir = std::env::temp_dir().join(format!("gameup-tui-target-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);

    // Missing directory: fresh install.
    assert_eq!(check_target(&dir), TargetState::Missing);

    // Empty directory.
    std::fs::create_dir_all(&dir).unwrap();
    assert_eq!(check_target(&dir), TargetState::Empty);

    // Non-empty directory: replacement confirmation needed.
    std::fs::write(dir.join("file.txt"), b"x").unwrap();
    assert_eq!(check_target(&dir), TargetState::NonEmpty);

    // A file is not a directory.
    assert_eq!(
        check_target(&dir.join("file.txt")),
        TargetState::NotADirectory
    );

    // A path through a file component cannot be inspected.
    match check_target(&dir.join("file.txt").join("nested")) {
        TargetState::Error(_) => {}
        other => panic!("expected an error state, got {other:?}"),
    }

    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn torrent_source_spec_resolves_magnet_file_and_http() {
    // Magnet URIs pass through.
    match torrent_spec("magnet:?xt=abc") {
        Ok(TorrentSourceSpec::Magnet(uri)) => assert_eq!(uri, "magnet:?xt=abc"),
        other => panic!("expected a magnet spec, got {other:?}"),
    }

    // http(s) URLs are rejected like the CLI does.
    assert!(torrent_spec("http://example.com/a.torrent").is_err());
    assert!(torrent_spec("https://example.com/a.torrent").is_err());

    // A real file reads as raw bytes.
    let path = std::env::temp_dir().join(format!("gameup-tui-spec-{}.torrent", std::process::id()));
    std::fs::write(&path, b"metainfo").unwrap();
    match torrent_spec(path.to_str().unwrap()) {
        Ok(TorrentSourceSpec::Bytes(bytes)) => assert_eq!(bytes, b"metainfo"),
        other => panic!("expected bytes, got {other:?}"),
    }
    std::fs::remove_file(&path).unwrap();

    // A missing file is an error, not a panic.
    assert!(torrent_spec("/nonexistent/gameup-spec.torrent").is_err());
}
