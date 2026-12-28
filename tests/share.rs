use gameup::share::{self, ShareCode, ShareError, ShareOptions, ShareProgress};
use gameup::torrent::{self, Seeder, TorrentConfig, TorrentSourceSpec};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};
use std::time::Duration;

static NETWORK_TEST_LOCK: Mutex<()> = Mutex::new(());

fn network_test_guard() -> MutexGuard<'static, ()> {
    NETWORK_TEST_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn temp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("gameup-share-{}-{tag}", std::process::id()));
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

fn write_file(root: &Path, rel: &str, bytes: &[u8]) {
    let path = root.join(rel);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).unwrap();
    }
    std::fs::write(path, bytes).unwrap();
}

fn sample_folder(root: &Path) -> (Vec<u8>, Vec<u8>) {
    let a = b"hello".to_vec();
    let b = pseudo_random(70_000, 7);
    write_file(root, "a.txt", &a);
    write_file(root, "sub/b.bin", &b);
    write_file(root, "skip.txt", b"excluded file");
    write_file(root, "sub2/note.txt", b"excluded dir");
    (a, b)
}

fn config_for(dir: &Path, save_name: &str, listen_port: u16) -> TorrentConfig {
    TorrentConfig {
        save_dir: dir.join(save_name),
        listen_port,
        initial_peers: Vec::new(),
        enable_dht: false,
        enable_lsd: false,
        enable_upnp: false,
        timeout: Duration::from_secs(60),
        ..TorrentConfig::default()
    }
}

fn nonempty_file_bytes(root: &Path) -> u64 {
    let mut total = 0;
    if let Ok(entries) = std::fs::read_dir(root) {
        for entry in entries.flatten() {
            let meta = std::fs::symlink_metadata(entry.path()).unwrap();
            if meta.is_dir() {
                total += nonempty_file_bytes(&entry.path());
            } else if meta.is_file() {
                total += meta.len();
            }
        }
    }
    total
}

#[test]
fn folder_share_builds_multi_file_torrent_skipping_excluded_entries() {
    let dir = temp_dir("build");
    let pack = dir.join("pack");
    let (a, b) = sample_folder(&pack);
    // Exclusions with normalization variants must all match.
    let excluded: BTreeSet<PathBuf> = ["./skip.txt", "sub2/"]
        .into_iter()
        .map(PathBuf::from)
        .collect();

    let built = share::build_folder_torrent(&pack, &excluded, 16 * 1024).unwrap();
    let meta = &built.meta;
    assert_eq!(meta.name, "pack");
    assert_eq!(meta.total_size, (a.len() + b.len()) as u64);
    assert_eq!(meta.info_hash.len(), 40);
    assert!(meta.info_hash.chars().all(|c| c.is_ascii_hexdigit()));
    assert_eq!(meta.sha256.len(), 64);
    assert!(meta.sha256.chars().all(|c| c.is_ascii_hexdigit()));
    assert!(!built.torrent.is_empty());

    let files: Vec<(&str, u64, u64)> = meta
        .files
        .iter()
        .map(|f| (f.path.as_str(), f.offset, f.size))
        .collect();
    assert_eq!(
        files,
        vec![
            ("a.txt", 0, a.len() as u64),
            ("sub/b.bin", a.len() as u64, b.len() as u64),
        ]
    );
    assert_eq!(meta.piece_length, 16 * 1024);
    let expected_pieces = meta.total_size.div_ceil(meta.piece_length) as usize;
    assert_eq!(meta.num_pieces, expected_pieces);

    // Deterministic: the same folder and exclusions build the same identity.
    let again = share::build_folder_torrent(&pack, &excluded, 16 * 1024).unwrap();
    assert_eq!(again.meta.info_hash, meta.info_hash);
    assert_eq!(again.meta.sha256, meta.sha256);
    assert_eq!(again.torrent, built.torrent);

    // Excluding everything leaves nothing to share.
    let all: BTreeSet<PathBuf> = ["a.txt", "sub", "skip.txt", "sub2"]
        .into_iter()
        .map(PathBuf::from)
        .collect();
    assert!(matches!(
        share::build_folder_torrent(&pack, &all, 16 * 1024),
        Err(ShareError::NoFiles)
    ));
    assert!(matches!(
        share::build_folder_torrent(&dir.join("missing"), &BTreeSet::new(), 0),
        Err(ShareError::Io(_))
    ));

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn share_code_round_trips_and_rejects_invalid_input() {
    let code = ShareCode::new(
        "Crime Simulator",
        "0123456789abcdef0123456789abcdef01234567",
        "127.0.0.1:6881",
        "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff",
    )
    .unwrap();
    let text = code.encode();
    assert!(text.starts_with("gameup://share/1/"));
    assert!(!text.contains(char::is_whitespace));

    let decoded = ShareCode::decode(&text).unwrap();
    assert_eq!(decoded, code);
    assert_eq!(decoded.name(), "Crime Simulator");
    assert_eq!(decoded.info_hash(), code.info_hash());
    assert_eq!(decoded.peer(), "127.0.0.1:6881");
    assert_eq!(decoded.sha256(), code.sha256());

    let magnet = code.magnet();
    assert!(magnet.starts_with("magnet:?"));
    assert!(magnet.contains(&format!("xt=urn:btih:{}", code.info_hash())));
    assert!(magnet.contains(&format!("x.pe={}", code.peer())));

    // Field values are validated on construction and normalized.
    let upper = ShareCode::new(
        "n",
        &code.info_hash().to_ascii_uppercase(),
        code.peer(),
        &code.sha256().to_ascii_uppercase(),
    )
    .unwrap();
    assert_eq!(upper.info_hash(), code.info_hash());
    assert_eq!(upper.sha256(), code.sha256());
    assert!(ShareCode::new("n", "abc", "127.0.0.1:1", code.sha256()).is_err());
    assert!(ShareCode::new("n", code.info_hash(), "not-an-address", code.sha256()).is_err());
    assert!(ShareCode::new("n", code.info_hash(), "127.0.0.1:1", "zz").is_err());
    assert!(ShareCode::new("", code.info_hash(), "127.0.0.1:1", code.sha256()).is_err());

    // Malformed share codes fail cleanly.
    assert!(matches!(
        ShareCode::decode("https://example.com"),
        Err(ShareError::InvalidPrefix)
    ));
    assert!(matches!(
        ShareCode::decode("gameup://share/2/AAAA"),
        Err(ShareError::UnsupportedVersion(2))
    ));
    assert!(matches!(
        ShareCode::decode("gameup://share/1/@@not-base64@@"),
        Err(ShareError::Payload(_))
    ));
    assert!(matches!(
        ShareCode::decode("gameup://share/1/bm90IGpzb24"),
        Err(ShareError::Payload(_))
    ));
    let missing_field = ShareCode::decode(&format!(
        "gameup://share/1/{}",
        base64_url(format!("{{\"name\":\"x\",\"info_hash\":\"{}\"}}", code.info_hash()).as_bytes())
    ));
    assert!(matches!(
        missing_field,
        Err(ShareError::InvalidField { .. })
    ));
    let bad_fingerprint = ShareCode::decode(&format!(
        "gameup://share/1/{}",
        base64_url(
            format!(
                "{{\"name\":\"x\",\"info_hash\":\"{}\",\"peer\":\"127.0.0.1:1\",\"sha256\":\"deadbeef\"}}",
                code.info_hash()
            )
            .as_bytes()
        )
    ));
    assert!(matches!(
        bad_fingerprint,
        Err(ShareError::InvalidField { .. })
    ));
}

fn base64_url(bytes: &[u8]) -> String {
    use base64::Engine;
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes)
}

#[test]
fn loopback_folder_share_metadata_matches_share_code_fingerprint() {
    let _network = network_test_guard();
    let dir = temp_dir("loopback");
    let pack = dir.join("pack");
    let (a, b) = sample_folder(&pack);
    let excluded: BTreeSet<PathBuf> = ["skip.txt", "sub2"]
        .into_iter()
        .map(PathBuf::from)
        .collect();
    let built = share::build_folder_torrent(&pack, &excluded, 16 * 1024).unwrap();
    let meta = &built.meta;

    let seed_port = torrent::pick_free_port().unwrap();
    let mut leech_port = torrent::pick_free_port().unwrap();
    while leech_port == seed_port {
        leech_port = torrent::pick_free_port().unwrap();
    }
    let mut seeder = Seeder::start_in(built.torrent.clone(), &dir, seed_port, false).unwrap();

    let code = ShareCode::new(
        &meta.name,
        &meta.info_hash,
        &format!("127.0.0.1:{seed_port}"),
        &meta.sha256,
    )
    .unwrap();
    let received = ShareCode::decode(&code.encode()).unwrap();

    // The peer is reached through the share code's magnet `x.pe` alone: no
    // out-of-band `initial_peers` are supplied.
    let config = config_for(&dir, "leech-work", leech_port);
    let fetched = share::fetch_share_metadata(&received, config.clone()).unwrap();
    seeder.tick();

    assert_eq!(fetched.name, "pack");
    assert_eq!(fetched.info_hash, meta.info_hash);
    assert_eq!(fetched.sha256, meta.sha256);
    assert_eq!(fetched.piece_length, 16 * 1024);
    assert_eq!(fetched.total_size, meta.total_size);
    assert_eq!(fetched.num_pieces, meta.num_pieces);
    let files: Vec<(&str, u64, u64)> = fetched
        .files
        .iter()
        .map(|f| (f.path.as_str(), f.offset, f.size))
        .collect();
    assert_eq!(
        files,
        vec![
            ("a.txt", 0, a.len() as u64),
            ("sub/b.bin", a.len() as u64, b.len() as u64),
        ]
    );
    // Fetching metadata must not download content pieces.
    assert_eq!(
        nonempty_file_bytes(&config.save_dir),
        0,
        "metadata fetch wrote content into {:?}",
        config.save_dir
    );

    // A share code with the wrong fingerprint is rejected before any change.
    let tampered = ShareCode::new(
        received.name(),
        received.info_hash(),
        received.peer(),
        &"f".repeat(64),
    )
    .unwrap();
    assert!(matches!(
        share::fetch_share_metadata(&tampered, config),
        Err(ShareError::FingerprintMismatch { .. })
    ));
    // ... and so is one naming a different torrent (info-hash mismatch).
    assert!(matches!(
        received.verify_metadata(&share::TorrentMeta {
            info_hash: "0".repeat(40),
            ..fetched.clone()
        }),
        Err(ShareError::InfoHashMismatch { .. })
    ));

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn metadata_pieces_match_content_for_a_later_local_comparison() {
    // The receiver's plan has to know each piece's expected SHA-1 so it can
    // compare local files without downloading. Verify the metadata exposes
    // exactly one 20-byte hash per piece, in order, for the folder share.
    let dir = temp_dir("piece-hashes");
    let pack = dir.join("pack");
    write_file(&pack, "a.bin", &pseudo_random(20_000, 1));
    write_file(&pack, "b.bin", &pseudo_random(20_000, 2));
    let built = share::build_folder_torrent(&pack, &BTreeSet::new(), 16 * 1024).unwrap();
    let meta = &built.meta;
    assert_eq!(meta.num_pieces, 3);
    assert_eq!(meta.piece_hashes.len(), 3);
    for hash in &meta.piece_hashes {
        assert_eq!(hash.len(), 40);
        assert!(hash.chars().all(|c| c.is_ascii_hexdigit()));
    }
    // The hash of the bytes in the first piece must equal the first expected
    // piece hash.
    let all = std::fs::read(pack.join("a.bin")).unwrap();
    let first_piece = &all[..16 * 1024];
    assert_eq!(meta.piece_hashes[0], sha1_hex(first_piece));

    // Metadata exposes the exact file order and offsets.
    let layout: Vec<(&str, u64)> = meta
        .files
        .iter()
        .map(|f| (f.path.as_str(), f.offset))
        .collect();
    assert_eq!(layout, vec![("a.bin", 0), ("b.bin", 20_000)]);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn single_file_archive_torrent_metadata_uses_the_file_as_its_root() {
    let dir = temp_dir("single-file");
    let archive = dir.join("game.zip");
    let bytes = pseudo_random(40_000, 3);
    std::fs::write(&archive, &bytes).unwrap();
    let torrent_bytes = torrent::create_torrent_bytes(&archive, 16 * 1024).unwrap();

    let leech_port = torrent::pick_free_port().unwrap();
    let meta = share::fetch_metadata(
        TorrentSourceSpec::Bytes(torrent_bytes.clone()),
        config_for(&dir, "leech-work", leech_port),
    )
    .unwrap();
    assert_eq!(meta.name, "game.zip");
    assert_eq!(meta.files.len(), 1);
    assert_eq!(meta.files[0].path, "game.zip");
    assert_eq!(meta.files[0].offset, 0);
    assert_eq!(meta.files[0].size, bytes.len() as u64);
    assert_eq!(meta.total_size, bytes.len() as u64);
    assert_eq!(
        meta.info_hash,
        gameup::lt::torrent_info_hash_hex(&torrent_bytes).unwrap()
    );
    assert_eq!(
        meta.sha256,
        gameup::lt::torrent_fingerprint_hex(&torrent_bytes).unwrap()
    );
    assert_eq!(meta.piece_hashes[0], sha1_hex(&bytes[..16 * 1024]));

    let _ = std::fs::remove_dir_all(&dir);
}

fn sha1_hex(bytes: &[u8]) -> String {
    // Minimal SHA-1 for the test oracle (the core uses libtorrent's hasher).
    let mut h: [u32; 5] = [0x67452301, 0xEFCDAB89, 0x98BADCFE, 0x10325476, 0xC3D2E1F0];
    let bit_len = (bytes.len() as u64).wrapping_mul(8);
    let mut msg = bytes.to_vec();
    msg.push(0x80);
    while msg.len() % 64 != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bit_len.to_be_bytes());
    for &chunk in msg.as_chunks::<64>().0 {
        let mut w = [0u32; 80];
        for (i, word) in chunk.as_chunks::<4>().0.iter().enumerate() {
            w[i] = u32::from_be_bytes(*word);
        }
        for i in 16..80 {
            w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
        }
        let (mut a, mut b, mut c, mut d, mut e) = (h[0], h[1], h[2], h[3], h[4]);
        for (i, &word) in w.iter().enumerate() {
            let (f, k) = match i {
                0..=19 => ((b & c) | ((!b) & d), 0x5A827999),
                20..=39 => (b ^ c ^ d, 0x6ED9EBA1),
                40..=59 => ((b & c) | (b & d) | (c & d), 0x8F1BBCDC),
                _ => (b ^ c ^ d, 0xCA62C1D6),
            };
            let temp = a
                .rotate_left(5)
                .wrapping_add(f)
                .wrapping_add(e)
                .wrapping_add(k)
                .wrapping_add(word);
            e = d;
            d = c;
            c = b.rotate_left(30);
            b = a;
            a = temp;
        }
        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
    }
    h.iter().map(|v| format!("{v:08x}")).collect()
}

fn next_port(other: u16) -> u16 {
    let mut port = torrent::pick_free_port().unwrap();
    while port == other {
        port = torrent::pick_free_port().unwrap();
    }
    port
}

fn paths(items: &[&str]) -> Vec<PathBuf> {
    items.iter().map(PathBuf::from).collect()
}

fn has_gameup_temp_files(root: &Path) -> bool {
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                stack.push(path);
            } else if path
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.ends_with(".gameup.tmp"))
            {
                return true;
            }
        }
    }
    false
}

#[test]
fn receiver_plans_and_applies_selective_changed_files_with_deletion_policy() {
    let _network = network_test_guard();
    let dir = temp_dir("receive");
    let sender_root = dir.join("sender");
    let pack = sender_root.join("pack");
    let keep_a = pseudo_random(32 * 1024, 11);
    let modify_new = pseudo_random(16 * 1024, 12);
    let missing_new = pseudo_random(16 * 1024, 13);
    let sub_keep = pseudo_random(32 * 1024, 14);
    write_file(&pack, "a_keep.bin", &keep_a);
    write_file(&pack, "b_modify.bin", &modify_new);
    write_file(&pack, "c_missing.bin", &missing_new);
    write_file(&pack, "sub/z_keep.bin", &sub_keep);
    write_file(&pack, "excluded_secret.txt", b"never shared");
    write_file(&pack, "excluded_dir/hidden.txt", b"never shared dir");
    let excluded: BTreeSet<PathBuf> = ["excluded_secret.txt", "excluded_dir"]
        .into_iter()
        .map(PathBuf::from)
        .collect();

    let built = share::build_folder_torrent(&pack, &excluded, 16 * 1024).unwrap();
    let meta = &built.meta;
    assert_eq!(meta.num_pieces, 6);
    let seed_root = sender_root.clone();
    let seed_port = torrent::pick_free_port().unwrap();
    let mut seeder = Seeder::start_in(built.torrent.clone(), &seed_root, seed_port, false).unwrap();
    let code = ShareCode::new(
        &meta.name,
        &meta.info_hash,
        &format!("127.0.0.1:{seed_port}"),
        &meta.sha256,
    )
    .unwrap();

    let target = dir.join("target");
    let old_modified = pseudo_random(16 * 1024, 99);
    write_file(&target, "a_keep.bin", &keep_a);
    write_file(&target, "b_modify.bin", &old_modified);
    write_file(&target, "sub/z_keep.bin", &sub_keep);
    write_file(&target, "delete_me.txt", b"orphan data");
    write_file(&target, "keep_me.txt", b"user data");
    write_file(
        &target,
        "excluded_secret.txt",
        b"local copy of excluded name",
    );
    write_file(&target, "excluded_dir/local_note.txt", b"kept local note");

    let mut options = ShareOptions::default();
    options
        .deletion
        .keep_files
        .insert(PathBuf::from("keep_me.txt"));
    options
        .deletion
        .keep_files
        .insert(PathBuf::from("excluded_dir/local_note.txt"));

    let plan_port = next_port(seed_port);
    let plan_config = config_for(&dir, "plan-save", plan_port);
    let plan = share::plan_share_update(
        &code,
        plan_config,
        &target,
        &options,
        &ShareProgress::silent(),
    )
    .unwrap();
    seeder.tick();

    assert_eq!(
        plan.changed
            .iter()
            .map(|c| c.path.clone())
            .collect::<Vec<_>>(),
        paths(&["b_modify.bin", "c_missing.bin"])
    );
    assert_eq!(plan.unchanged_count, 2);
    assert_eq!(
        plan.delete_files(),
        paths(&["delete_me.txt", "excluded_secret.txt"])
    );
    assert_eq!(
        plan.kept_files,
        paths(&["excluded_dir/local_note.txt", "keep_me.txt"])
    );
    assert_eq!(plan.pieces_needed, vec![2, 3]);
    assert_eq!(plan.pieces_reused, 4);
    assert_eq!(plan.bytes_to_download, 32 * 1024);
    assert_eq!(
        plan.meta
            .files
            .iter()
            .map(|f| f.path.as_str())
            .collect::<Vec<_>>(),
        vec![
            "a_keep.bin",
            "b_modify.bin",
            "c_missing.bin",
            "sub/z_keep.bin"
        ]
    );

    // Applying without confirming orphan deletion refuses before touching the
    // target or downloading content pieces.
    let unconfirmed_port = next_port(seed_port);
    let unconfirmed_config = config_for(&dir, "unconfirmed-save", unconfirmed_port);
    let unconfirmed_save = unconfirmed_config.save_dir.clone();
    let err = share::receive_share_update(
        &code,
        unconfirmed_config,
        &target,
        &options,
        &ShareProgress::silent(),
    )
    .unwrap_err();
    assert!(matches!(err, ShareError::DeletionNotConfirmed(_)));
    assert_eq!(
        std::fs::read(target.join("b_modify.bin")).unwrap(),
        old_modified
    );
    assert!(!target.join("c_missing.bin").exists());
    assert_eq!(
        std::fs::read(target.join("delete_me.txt")).unwrap(),
        b"orphan data"
    );
    assert_eq!(
        std::fs::read(target.join("excluded_secret.txt")).unwrap(),
        b"local copy of excluded name"
    );
    assert!(!has_gameup_temp_files(&target));
    assert_eq!(nonempty_file_bytes(&unconfirmed_save), 0);

    let mut confirmed = options.clone();
    confirmed.deletion.confirm_delete = true;
    let apply_port = next_port(seed_port);
    let apply_config = config_for(&dir, "apply-save", apply_port);
    let apply_save = apply_config.save_dir.clone();
    let report = share::receive_share_update(
        &code,
        apply_config,
        &target,
        &confirmed,
        &ShareProgress::silent(),
    )
    .unwrap();
    seeder.tick();

    assert_eq!(report.files_written, 2);
    assert_eq!(report.files_skipped, 0);
    assert_eq!(report.files_deleted, 2);
    assert_eq!(report.bytes_written, 32 * 1024);
    assert_eq!(report.pieces_downloaded, 2);
    assert_eq!(report.piece_bytes_downloaded, 32 * 1024);
    assert_eq!(report.payload_download, 32 * 1024);
    assert_eq!(
        report.files_kept,
        paths(&["excluded_dir/local_note.txt", "keep_me.txt"])
    );
    assert_eq!(nonempty_file_bytes(&apply_save), 0);

    assert_eq!(std::fs::read(target.join("a_keep.bin")).unwrap(), keep_a);
    assert_eq!(
        std::fs::read(target.join("b_modify.bin")).unwrap(),
        modify_new
    );
    assert_eq!(
        std::fs::read(target.join("c_missing.bin")).unwrap(),
        missing_new
    );
    assert_eq!(
        std::fs::read(target.join("sub/z_keep.bin")).unwrap(),
        sub_keep
    );
    assert_eq!(
        std::fs::read(target.join("keep_me.txt")).unwrap(),
        b"user data"
    );
    assert_eq!(
        std::fs::read(target.join("excluded_dir/local_note.txt")).unwrap(),
        b"kept local note"
    );
    assert!(!target.join("excluded_dir/hidden.txt").exists());
    assert!(!target.join("delete_me.txt").exists());
    assert!(!target.join("excluded_secret.txt").exists());
    assert!(!has_gameup_temp_files(&target));

    // A second run with the same content is a no-op: nothing is downloaded,
    // written, or deleted.
    let noop_port = next_port(seed_port);
    let noop_config = config_for(&dir, "noop-save", noop_port);
    let noop_save = noop_config.save_dir.clone();
    let again = share::receive_share_update(
        &code,
        noop_config,
        &target,
        &confirmed,
        &ShareProgress::silent(),
    )
    .unwrap();
    seeder.tick();
    assert_eq!(again.files_written, 0);
    assert_eq!(again.files_deleted, 0);
    assert_eq!(again.pieces_downloaded, 0);
    assert_eq!(again.piece_bytes_downloaded, 0);
    assert_eq!(again.payload_download, 0);
    assert_eq!(nonempty_file_bytes(&noop_save), 0);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn receiver_reuses_matching_pieces_across_file_boundaries() {
    let _network = network_test_guard();
    let dir = temp_dir("receive-boundary");
    let sender_root = dir.join("sender");
    let pack = sender_root.join("pack");
    let a_new = pseudo_random(20_000, 21);
    let b = pseudo_random(20_000, 22);
    write_file(&pack, "a.bin", &a_new);
    write_file(&pack, "b.bin", &b);
    let built = share::build_folder_torrent(&pack, &BTreeSet::new(), 16 * 1024).unwrap();
    let meta = &built.meta;
    assert_eq!(meta.num_pieces, 3);
    assert_eq!(meta.piece_hashes.len(), 3);

    let seed_port = torrent::pick_free_port().unwrap();
    let mut seeder =
        Seeder::start_in(built.torrent.clone(), &sender_root, seed_port, false).unwrap();
    let code = ShareCode::new(
        &meta.name,
        &meta.info_hash,
        &format!("127.0.0.1:{seed_port}"),
        &meta.sha256,
    )
    .unwrap();

    let target = dir.join("target");
    let mut a_old = a_new.clone();
    a_old[100] ^= 0xFF;
    write_file(&target, "a.bin", &a_old);
    write_file(&target, "b.bin", &b);

    let options = ShareOptions {
        deletion: gameup::diff::DeletionOptions {
            keep_files: BTreeSet::new(),
            confirm_delete: true,
        },
        ..ShareOptions::default()
    };
    let port = next_port(seed_port);
    let config = config_for(&dir, "boundary-save", port);
    let plan = share::plan_share_update(&code, config, &target, &options, &ShareProgress::silent())
        .unwrap();
    seeder.tick();
    assert_eq!(plan.pieces_needed, vec![0]);
    assert_eq!(plan.pieces_reused, 2);
    assert_eq!(
        plan.changed
            .iter()
            .map(|c| c.path.clone())
            .collect::<Vec<_>>(),
        paths(&["a.bin"])
    );
    assert_eq!(plan.unchanged_count, 1);

    let port = next_port(seed_port);
    let config = config_for(&dir, "boundary-apply-save", port);
    let report =
        share::receive_share_update(&code, config, &target, &options, &ShareProgress::silent())
            .unwrap();
    seeder.tick();
    assert_eq!(report.files_written, 1);
    assert_eq!(report.files_deleted, 0);
    assert_eq!(report.pieces_downloaded, 1);
    assert_eq!(report.piece_bytes_downloaded, 16 * 1024);
    assert_eq!(report.bytes_written, 20_000);
    assert_eq!(std::fs::read(target.join("a.bin")).unwrap(), a_new);
    assert_eq!(std::fs::read(target.join("b.bin")).unwrap(), b);
    assert!(!has_gameup_temp_files(&target));

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn receiver_rejects_tampered_share_code_before_touching_target() {
    let _network = network_test_guard();
    let dir = temp_dir("receive-fingerprint");
    let sender_root = dir.join("sender");
    let pack = sender_root.join("pack");
    let content = pseudo_random(20_000, 31);
    write_file(&pack, "payload.bin", &content);
    let built = share::build_folder_torrent(&pack, &BTreeSet::new(), 16 * 1024).unwrap();
    let meta = &built.meta;

    let seed_port = torrent::pick_free_port().unwrap();
    let _seeder = Seeder::start_in(built.torrent.clone(), &sender_root, seed_port, false).unwrap();
    let bad_code = ShareCode::new(
        &meta.name,
        &meta.info_hash,
        &format!("127.0.0.1:{seed_port}"),
        &"f".repeat(64),
    )
    .unwrap();

    let target = dir.join("target");
    write_file(&target, "sentinel.txt", b"untouched");

    let port = next_port(seed_port);
    let config = config_for(&dir, "fingerprint-save", port);
    let err = share::receive_share_update(
        &bad_code,
        config,
        &target,
        &ShareOptions::default(),
        &ShareProgress::silent(),
    )
    .unwrap_err();
    assert!(matches!(err, ShareError::FingerprintMismatch { .. }));
    assert_eq!(
        std::fs::read(target.join("sentinel.txt")).unwrap(),
        b"untouched"
    );
    assert!(!target.join("payload.bin").exists());
    assert!(!has_gameup_temp_files(&target));

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn receiver_atomic_write_failure_keeps_existing_path_and_removes_temp() {
    let _network = network_test_guard();
    let dir = temp_dir("receive-atomic-failure");
    let sender_root = dir.join("sender");
    let pack = sender_root.join("pack");
    let content = pseudo_random(20_000, 41);
    write_file(&pack, "conflict.bin", &content);
    let built = share::build_folder_torrent(&pack, &BTreeSet::new(), 16 * 1024).unwrap();
    let meta = &built.meta;

    let seed_port = torrent::pick_free_port().unwrap();
    let mut seeder =
        Seeder::start_in(built.torrent.clone(), &sender_root, seed_port, false).unwrap();
    let code = ShareCode::new(
        &meta.name,
        &meta.info_hash,
        &format!("127.0.0.1:{seed_port}"),
        &meta.sha256,
    )
    .unwrap();

    let target = dir.join("target");
    write_file(
        &target,
        "conflict.bin/inside.txt",
        b"existing directory data",
    );
    let mut options = ShareOptions {
        deletion: gameup::diff::DeletionOptions {
            keep_files: BTreeSet::new(),
            confirm_delete: true,
        },
        ..ShareOptions::default()
    };
    options
        .deletion
        .keep_files
        .insert(PathBuf::from("conflict.bin/inside.txt"));
    let port = next_port(seed_port);
    let config = config_for(&dir, "atomic-failure-save", port);
    let err =
        share::receive_share_update(&code, config, &target, &options, &ShareProgress::silent())
            .unwrap_err();
    seeder.tick();
    assert!(
        matches!(err, ShareError::FileFailed { .. }),
        "unexpected error: {err:?}"
    );
    assert!(target.join("conflict.bin").is_dir());
    assert_eq!(
        std::fs::read(target.join("conflict.bin/inside.txt")).unwrap(),
        b"existing directory data"
    );
    assert!(!has_gameup_temp_files(&target));

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn receiver_does_not_rewrite_same_size_neighbor_sharing_changed_piece() {
    let _network = network_test_guard();
    let dir = temp_dir("receive-skip-equal");
    let sender_root = dir.join("sender");
    let pack = sender_root.join("pack");
    let a = pseudo_random(20_000, 51);
    let b = pseudo_random(20_000, 52);
    write_file(&pack, "a.bin", &a);
    write_file(&pack, "b.bin", &b);
    let built = share::build_folder_torrent(&pack, &BTreeSet::new(), 16 * 1024).unwrap();
    let meta = &built.meta;
    assert_eq!(meta.num_pieces, 3);

    let seed_port = torrent::pick_free_port().unwrap();
    let mut seeder =
        Seeder::start_in(built.torrent.clone(), &sender_root, seed_port, false).unwrap();
    let code = ShareCode::new(
        &meta.name,
        &meta.info_hash,
        &format!("127.0.0.1:{seed_port}"),
        &meta.sha256,
    )
    .unwrap();

    let target = dir.join("target");
    let mut a_old = a.clone();
    // Change a byte in a's tail, which shares piece 1 with b's head.
    a_old[17_000] ^= 0xFF;
    write_file(&target, "a.bin", &a_old);
    write_file(&target, "b.bin", &b);

    let options = ShareOptions {
        deletion: gameup::diff::DeletionOptions {
            keep_files: BTreeSet::new(),
            confirm_delete: true,
        },
        ..ShareOptions::default()
    };
    let port = next_port(seed_port);
    let config = config_for(&dir, "skip-equal-plan", port);
    let plan = share::plan_share_update(&code, config, &target, &options, &ShareProgress::silent())
        .unwrap();
    seeder.tick();
    // Piece 1 is shared by both files, so both are initial candidates, but
    // only piece 1 is downloaded.
    assert_eq!(plan.pieces_needed, vec![1]);
    assert_eq!(plan.pieces_reused, 2);
    assert_eq!(
        plan.changed
            .iter()
            .map(|c| c.path.clone())
            .collect::<Vec<_>>(),
        paths(&["a.bin", "b.bin"])
    );
    assert_eq!(plan.unchanged_count, 0);

    let port = next_port(seed_port);
    let config = config_for(&dir, "skip-equal-apply", port);
    let report =
        share::receive_share_update(&code, config, &target, &options, &ShareProgress::silent())
            .unwrap();
    seeder.tick();
    assert_eq!(report.files_written, 1);
    assert_eq!(report.files_skipped, 1);
    assert_eq!(report.pieces_downloaded, 1);
    assert_eq!(report.bytes_written, 20_000);
    assert_eq!(std::fs::read(target.join("a.bin")).unwrap(), a);
    assert_eq!(std::fs::read(target.join("b.bin")).unwrap(), b);
    assert!(!has_gameup_temp_files(&target));

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn receiver_deletes_orphans_blocking_new_paths_before_writing() {
    let _network = network_test_guard();
    let dir = temp_dir("receive-orphan-block");
    let sender_root = dir.join("sender");
    let pack = sender_root.join("pack");
    write_file(&pack, "a/b.txt", b"nested new file");
    write_file(&pack, "c", b"new top-level file");
    let built = share::build_folder_torrent(&pack, &BTreeSet::new(), 16 * 1024).unwrap();
    let meta = &built.meta;
    let seed_port = torrent::pick_free_port().unwrap();
    let mut seeder =
        Seeder::start_in(built.torrent.clone(), &sender_root, seed_port, false).unwrap();
    let code = ShareCode::new(
        &meta.name,
        &meta.info_hash,
        &format!("127.0.0.1:{seed_port}"),
        &meta.sha256,
    )
    .unwrap();

    let target = dir.join("target");
    write_file(&target, "a", b"orphan file blocking a directory");
    write_file(&target, "c/old.txt", b"orphan directory blocking a file");
    let options = ShareOptions {
        deletion: gameup::diff::DeletionOptions {
            keep_files: BTreeSet::new(),
            confirm_delete: true,
        },
        ..ShareOptions::default()
    };
    let port = next_port(seed_port);
    let config = config_for(&dir, "orphan-block-save", port);
    let save_dir = config.save_dir.clone();
    let report =
        share::receive_share_update(&code, config, &target, &options, &ShareProgress::silent())
            .unwrap();
    seeder.tick();
    assert_eq!(report.files_written, 2);
    assert_eq!(report.files_deleted, 2);
    assert_eq!(
        std::fs::read(target.join("a/b.txt")).unwrap(),
        b"nested new file"
    );
    assert!(target.join("a").is_dir());
    assert_eq!(
        std::fs::read(target.join("c")).unwrap(),
        b"new top-level file"
    );
    assert!(!target.join("c/old.txt").exists());
    assert_eq!(nonempty_file_bytes(&save_dir), 0);
    assert!(!has_gameup_temp_files(&target));

    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(unix)]
#[test]
fn receiver_rejects_symlinked_parent_without_writing_outside_target() {
    let _network = network_test_guard();
    let dir = temp_dir("receive-symlink-parent");
    let sender_root = dir.join("sender");
    let pack = sender_root.join("pack");
    write_file(&pack, "sub/evil.bin", b"must stay inside target");
    let built = share::build_folder_torrent(&pack, &BTreeSet::new(), 16 * 1024).unwrap();
    let meta = &built.meta;
    let seed_port = torrent::pick_free_port().unwrap();
    let mut seeder =
        Seeder::start_in(built.torrent.clone(), &sender_root, seed_port, false).unwrap();
    let code = ShareCode::new(
        &meta.name,
        &meta.info_hash,
        &format!("127.0.0.1:{seed_port}"),
        &meta.sha256,
    )
    .unwrap();

    let target = dir.join("target");
    let outside = dir.join("outside");
    std::fs::create_dir_all(&target).unwrap();
    std::fs::create_dir_all(&outside).unwrap();
    std::os::unix::fs::symlink(&outside, target.join("sub")).unwrap();
    let mut options = ShareOptions::default();
    // Keep the symlink (rather than deleting it as an orphan) so the writer
    // must refuse to traverse it.
    options.deletion.keep_files.insert(PathBuf::from("sub"));
    let port = next_port(seed_port);
    let config = config_for(&dir, "symlink-save", port);
    let save_dir = config.save_dir.clone();
    let err =
        share::receive_share_update(&code, config, &target, &options, &ShareProgress::silent())
            .unwrap_err();
    seeder.tick();
    assert!(
        matches!(err, ShareError::UnsafePath(_)),
        "unexpected error: {err:?}"
    );
    assert!(!outside.join("evil.bin").exists());
    assert!(
        std::fs::symlink_metadata(target.join("sub"))
            .unwrap()
            .file_type()
            .is_symlink()
    );
    assert_eq!(nonempty_file_bytes(&save_dir), 0);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn receiver_preserves_kept_file_with_atomic_temp_name() {
    let _network = network_test_guard();
    let dir = temp_dir("receive-kept-temp");
    let sender_root = dir.join("sender");
    let pack = sender_root.join("pack");
    let content = pseudo_random(20_000, 61);
    write_file(&pack, "conflict.bin", &content);
    let built = share::build_folder_torrent(&pack, &BTreeSet::new(), 16 * 1024).unwrap();
    let meta = &built.meta;
    let seed_port = torrent::pick_free_port().unwrap();
    let mut seeder =
        Seeder::start_in(built.torrent.clone(), &sender_root, seed_port, false).unwrap();
    let code = ShareCode::new(
        &meta.name,
        &meta.info_hash,
        &format!("127.0.0.1:{seed_port}"),
        &meta.sha256,
    )
    .unwrap();

    let target = dir.join("target");
    write_file(
        &target,
        ".conflict.bin.gameup.tmp",
        b"precious kept temp-looking file",
    );
    let mut options = ShareOptions::default();
    options
        .deletion
        .keep_files
        .insert(PathBuf::from(".conflict.bin.gameup.tmp"));
    let port = next_port(seed_port);
    let config = config_for(&dir, "kept-temp-save", port);
    let save_dir = config.save_dir.clone();
    let report =
        share::receive_share_update(&code, config, &target, &options, &ShareProgress::silent())
            .unwrap();
    seeder.tick();
    assert_eq!(report.files_written, 1);
    assert_eq!(report.files_deleted, 0);
    assert_eq!(std::fs::read(target.join("conflict.bin")).unwrap(), content);
    assert_eq!(
        std::fs::read(target.join(".conflict.bin.gameup.tmp")).unwrap(),
        b"precious kept temp-looking file"
    );
    let names: BTreeSet<_> = std::fs::read_dir(&target)
        .unwrap()
        .flatten()
        .map(|entry| entry.file_name())
        .collect();
    assert_eq!(
        names,
        [
            std::ffi::OsString::from("conflict.bin"),
            std::ffi::OsString::from(".conflict.bin.gameup.tmp"),
        ]
        .into_iter()
        .collect()
    );
    assert_eq!(nonempty_file_bytes(&save_dir), 0);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn receiver_emits_progress_events_for_plan_write_delete_and_keep() {
    use std::sync::{Arc, Mutex};

    let _network = network_test_guard();
    let dir = temp_dir("receive-events");
    let sender_root = dir.join("sender");
    let pack = sender_root.join("pack");
    write_file(&pack, "new.bin", &pseudo_random(20_000, 71));
    let built = share::build_folder_torrent(&pack, &BTreeSet::new(), 16 * 1024).unwrap();
    let meta = &built.meta;
    let seed_port = torrent::pick_free_port().unwrap();
    let mut seeder =
        Seeder::start_in(built.torrent.clone(), &sender_root, seed_port, false).unwrap();
    let code = ShareCode::new(
        &meta.name,
        &meta.info_hash,
        &format!("127.0.0.1:{seed_port}"),
        &meta.sha256,
    )
    .unwrap();

    let target = dir.join("target");
    write_file(&target, "delete.bin", b"orphan");
    write_file(&target, "keep.bin", b"kept");
    let mut options = ShareOptions::default();
    options.deletion.confirm_delete = true;
    options
        .deletion
        .keep_files
        .insert(PathBuf::from("keep.bin"));

    let events = Arc::new(Mutex::new(Vec::<&'static str>::new()));
    let sink = Arc::clone(&events);
    let progress = ShareProgress::new(move |event| {
        let tag = match event {
            share::ShareEvent::Metadata { .. } => "metadata",
            share::ShareEvent::Plan(_) => "plan",
            share::ShareEvent::DeletionWarning { .. } => "deletion-warning",
            share::ShareEvent::FileStarted { .. } => "file-started",
            share::ShareEvent::FileFinished { .. } => "file-finished",
            share::ShareEvent::FileDeleted { .. } => "file-deleted",
            share::ShareEvent::FileKept { .. } => "file-kept",
            share::ShareEvent::Complete(_) => "complete",
        };
        sink.lock().unwrap().push(tag);
    });

    let port = next_port(seed_port);
    let config = config_for(&dir, "events-save", port);
    let report = share::receive_share_update(&code, config, &target, &options, &progress).unwrap();
    seeder.tick();
    assert_eq!(report.files_written, 1);
    assert_eq!(report.files_deleted, 1);
    assert_eq!(
        *events.lock().unwrap(),
        vec![
            "metadata",
            "plan",
            "deletion-warning",
            "file-started",
            "file-finished",
            "file-deleted",
            "file-kept",
            "complete",
        ]
    );

    let _ = std::fs::remove_dir_all(&dir);
}

fn start_share(pack: &Path, excluded: &[&str]) -> (Seeder, ShareCode) {
    let excluded: BTreeSet<PathBuf> = excluded.iter().map(PathBuf::from).collect();
    let built = share::build_folder_torrent(pack, &excluded, 16 * 1024).unwrap();
    let meta = &built.meta;
    let sender_root = pack.parent().unwrap();
    let seed_port = torrent::pick_free_port().unwrap();
    let mut seeder =
        Seeder::start_in(built.torrent.clone(), sender_root, seed_port, false).unwrap();
    seeder.tick();
    let code = ShareCode::new(
        &meta.name,
        &meta.info_hash,
        &format!("127.0.0.1:{seed_port}"),
        &meta.sha256,
    )
    .unwrap();
    (seeder, code)
}

fn confirmed_options() -> ShareOptions {
    let mut options = ShareOptions::default();
    options.deletion.confirm_delete = true;
    options
}

#[test]
fn receiver_creates_missing_target_directory_and_nested_files() {
    let _network = network_test_guard();
    let dir = temp_dir("receive-missing-target");
    let pack = dir.join("sender/pack");
    let content = pseudo_random(20_000, 81);
    write_file(&pack, "a.bin", &content);
    write_file(&pack, "sub/b.txt", b"nested");
    let (mut seeder, code) = start_share(&pack, &[]);

    let target = dir.join("fresh/target");
    assert!(!target.exists());
    let port = next_port(0);
    let config = config_for(&dir, "missing-target-save", port);
    let report = share::receive_share_update(
        &code,
        config,
        &target,
        &ShareOptions::default(),
        &ShareProgress::silent(),
    )
    .unwrap();
    seeder.tick();
    assert_eq!(report.files_written, 2);
    assert_eq!(std::fs::read(target.join("a.bin")).unwrap(), content);
    assert_eq!(std::fs::read(target.join("sub/b.txt")).unwrap(), b"nested");
    assert!(!has_gameup_temp_files(&target));

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn building_a_share_with_only_empty_files_fails_with_a_clear_error() {
    let dir = temp_dir("all-empty-share");
    let pack = dir.join("pack");
    write_file(&pack, "empty-a.txt", b"");
    write_file(&pack, "sub/empty-b.txt", b"");
    let err = share::build_folder_torrent(&pack, &BTreeSet::new(), 16 * 1024).unwrap_err();
    assert!(
        matches!(err, ShareError::EmptyContent(_)),
        "unexpected error: {err:?}"
    );

    // Empty files are fine alongside non-empty content.
    write_file(&pack, "data.bin", b"content");
    let built = share::build_folder_torrent(&pack, &BTreeSet::new(), 16 * 1024).unwrap();
    assert_eq!(built.meta.files.len(), 3);
    assert_eq!(built.meta.total_size, 7);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn receiver_replaces_empty_blocking_directory_with_file() {
    let _network = network_test_guard();
    let dir = temp_dir("receive-empty-dir-block");
    let pack = dir.join("sender/pack");
    write_file(&pack, "a", b"now a file");
    let (mut seeder, code) = start_share(&pack, &[]);

    let target = dir.join("target");
    std::fs::create_dir_all(target.join("a")).unwrap();
    let port = next_port(0);
    let config = config_for(&dir, "empty-dir-apply", port);
    let report = share::receive_share_update(
        &code,
        config,
        &target,
        &ShareOptions::default(),
        &ShareProgress::silent(),
    )
    .unwrap();
    seeder.tick();
    assert_eq!(report.files_written, 1);
    assert_eq!(report.files_deleted, 0);
    assert_eq!(std::fs::read(target.join("a")).unwrap(), b"now a file");
    assert!(!has_gameup_temp_files(&target));

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn receiver_rejects_non_directory_parent_without_writing() {
    let _network = network_test_guard();
    let dir = temp_dir("receive-file-parent");
    let pack = dir.join("sender/pack");
    write_file(&pack, "sub/evil.bin", b"must not escape");
    let (mut seeder, code) = start_share(&pack, &[]);

    let target = dir.join("target");
    write_file(&target, "sub", b"plain file where a directory is expected");
    let mut options = confirmed_options();
    // Keep the blocking file so it remains in place as a non-directory parent.
    options.deletion.keep_files.insert(PathBuf::from("sub"));
    let port = next_port(0);
    let config = config_for(&dir, "file-parent-save", port);
    let err =
        share::receive_share_update(&code, config, &target, &options, &ShareProgress::silent())
            .unwrap_err();
    seeder.tick();
    assert!(
        matches!(err, ShareError::UnsafePath(_)),
        "unexpected error: {err:?}"
    );
    assert_eq!(
        std::fs::read(target.join("sub")).unwrap(),
        b"plain file where a directory is expected"
    );
    assert!(!has_gameup_temp_files(&target));

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn receiver_disk_budget_blocks_below_peak_and_low_space_needs_risk_confirmation() {
    let _network = network_test_guard();
    let dir = temp_dir("receive-disk-budget");
    let pack = dir.join("sender/pack");
    write_file(&pack, "big.bin", &pseudo_random(40_000, 91));
    let (mut seeder, code) = start_share(&pack, &[]);

    let target = dir.join("target");
    write_file(&target, "big.bin", b"old");

    let mut blocked = ShareOptions::default();
    blocked.disk.available_space_override = Some(1);
    let port = next_port(0);
    let config = config_for(&dir, "disk-block-plan", port);
    let plan = share::plan_share_update(&code, config, &target, &blocked, &ShareProgress::silent())
        .unwrap();
    seeder.tick();
    assert_eq!(plan.free_disk_bytes, Some(1));
    assert_eq!(plan.disk_accounting.net_change_bytes, 40_000 - 3);
    assert!(plan.disk_accounting.temporary_peak_bytes >= 40_000);

    let port = next_port(0);
    let config = config_for(&dir, "disk-block-apply", port);
    let err =
        share::receive_share_update(&code, config, &target, &blocked, &ShareProgress::silent())
            .unwrap_err();
    seeder.tick();
    assert!(
        matches!(
            err,
            ShareError::DiskBudget(gameup::disk::DiskBudgetError::Insufficient { .. })
        ),
        "unexpected error: {err:?}"
    );
    assert_eq!(std::fs::read(target.join("big.bin")).unwrap(), b"old");

    let mut unconfirmed_low = ShareOptions::default();
    unconfirmed_low.disk.low_space_mode = true;
    let port = next_port(0);
    let config = config_for(&dir, "disk-low-unconfirmed", port);
    let err = share::receive_share_update(
        &code,
        config,
        &target,
        &unconfirmed_low,
        &ShareProgress::silent(),
    )
    .unwrap_err();
    seeder.tick();
    assert!(
        matches!(
            err,
            ShareError::DiskBudget(gameup::disk::DiskBudgetError::LowSpaceRiskNotConfirmed)
        ),
        "unexpected error: {err:?}"
    );

    let mut low = ShareOptions::default();
    low.disk.low_space_mode = true;
    low.disk.confirm_low_space_risk = true;
    low.disk.available_space_override = Some(100_000);
    let port = next_port(0);
    let config = config_for(&dir, "disk-low-apply", port);
    let report =
        share::receive_share_update(&code, config, &target, &low, &ShareProgress::silent())
            .unwrap();
    seeder.tick();
    assert_eq!(report.files_written, 1);
    assert_eq!(
        std::fs::read(target.join("big.bin")).unwrap(),
        pseudo_random(40_000, 91)
    );
    assert!(!has_gameup_temp_files(&target));

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn receiver_optional_manifest_records_files_only_when_enabled() {
    let _network = network_test_guard();
    let dir = temp_dir("receive-manifest");
    let pack = dir.join("sender/pack");
    write_file(&pack, "a.bin", b"alpha");
    write_file(&pack, "sub/b.bin", b"beta");
    let (mut seeder, code) = start_share(&pack, &[]);

    let target = dir.join("target");
    let port = next_port(0);
    let config = config_for(&dir, "manifest-default", port);
    share::receive_share_update(
        &code,
        config,
        &target,
        &ShareOptions::default(),
        &ShareProgress::silent(),
    )
    .unwrap();
    seeder.tick();
    assert!(!manifest_path(&target).exists());

    let options = ShareOptions {
        use_manifest: true,
        ..ShareOptions::default()
    };
    let port = next_port(0);
    let config = config_for(&dir, "manifest-enabled", port);
    share::receive_share_update(&code, config, &target, &options, &ShareProgress::silent())
        .unwrap();
    seeder.tick();
    let manifest_path = manifest_path(&target);
    assert!(manifest_path.exists());
    let manifest = gameup::manifest::InstallManifest::load(&target)
        .unwrap()
        .expect("manifest should load");
    assert_eq!(manifest.entries.len(), 2);
    assert_eq!(manifest.entries[&PathBuf::from("a.bin")].size, 5);
    assert_eq!(manifest.entries[&PathBuf::from("sub/b.bin")].size, 4);

    let _ = std::fs::remove_dir_all(&dir);
}

fn manifest_path(target: &Path) -> PathBuf {
    target.join(gameup::manifest::MANIFEST_FILENAME)
}

#[test]
fn folder_tree_entries_and_build_share_exclusions() {
    let dir = temp_dir("tree");
    let pack = dir.join("pack");
    let (a, b) = sample_folder(&pack);
    #[cfg(unix)]
    std::os::unix::fs::symlink(pack.join("a.txt"), pack.join("link.txt")).unwrap();

    let entries = share::list_folder_entries(&pack).unwrap();
    let summary: Vec<(&str, bool)> = entries
        .iter()
        .map(|e| (e.path.as_str(), e.is_dir))
        .collect();
    assert_eq!(
        summary,
        vec![
            ("a.txt", false),
            ("skip.txt", false),
            ("sub", true),
            ("sub/b.bin", false),
            ("sub2", true),
            ("sub2/note.txt", false),
        ]
    );
    assert_eq!(entries[0].size, a.len() as u64);
    assert_eq!(entries[3].size, b.len() as u64);
    assert!(matches!(
        share::list_folder_entries(&pack.join("a.txt")),
        Err(ShareError::InvalidFolder(_))
    ));

    // Unchecking a folder excludes its subtree from both the tree and code.
    let excluded: BTreeSet<PathBuf> = [PathBuf::from("sub2")].into_iter().collect();
    let prepared =
        share::build_share(&pack, &excluded, 16 * 1024, 6881, Some("127.0.0.1")).unwrap();
    assert_eq!(prepared.info.name, "pack");
    assert_eq!(prepared.info.peer, "127.0.0.1:6881");
    assert_eq!(prepared.info.files, 3);
    assert_eq!(
        prepared.info.total_size,
        (a.len() + b.len() + "excluded file".len()) as u64
    );
    let decoded = ShareCode::decode(&prepared.info.code).unwrap();
    assert_eq!(decoded.info_hash(), prepared.info.info_hash);
    assert_eq!(decoded.sha256(), prepared.info.sha256);
    assert_eq!(decoded.peer(), "127.0.0.1:6881");
    assert!(matches!(
        share::build_share(&pack, &excluded, 1024, 6881, Some("not-an-ip")),
        Err(ShareError::InvalidField {
            field: "peer_ip",
            ..
        })
    ));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn flow_share_session_reports_ready_and_stops_cleanly() {
    use gameup::flow::{self, ShareRequest, ShareSessionEvent};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::mpsc;

    let _network = network_test_guard();
    let dir = temp_dir("session");
    let pack = dir.join("pack");
    write_file(&pack, "a.txt", b"hello ");
    write_file(&pack, "skip.txt", b"excluded");
    write_file(&pack, "sub/b.bin", &pseudo_random(4096, 3));
    let port = torrent::pick_free_port().unwrap();
    let excluded: BTreeSet<PathBuf> = [PathBuf::from("skip.txt")].into_iter().collect();
    let req = ShareRequest {
        folder: pack.clone(),
        excluded,
        piece_size: 16 * 1024,
        port,
        dht: false,
        lsd: false,
        download_limit: 0,
        upload_limit: 0,
        max_connections: 0,
        peer_ip: Some("127.0.0.1".into()),
    };
    let prepared = flow::prepare_share(&req).unwrap();
    let stopping = std::sync::Arc::new(AtomicBool::new(false));
    let stop_thread = stopping.clone();
    let (tx, rx) = mpsc::channel();
    let join = std::thread::spawn(move || {
        let result = flow::run_share(&prepared, &req, &stop_thread, |event| {
            let _ = tx.send(event);
        });
        assert!(result.is_ok(), "share session failed: {result:?}");
    });
    let info = loop {
        match rx.recv_timeout(Duration::from_secs(10)).unwrap() {
            ShareSessionEvent::Ready(info) => break info,
            ShareSessionEvent::Status(_) => {}
        }
    };
    assert_eq!(info.files, 2);
    assert_eq!(info.peer, format!("127.0.0.1:{port}"));

    let code = ShareCode::decode(&info.code).unwrap();
    let config = config_for(&dir, "receiver", torrent::pick_free_port().unwrap());
    let target = dir.join("target");
    let progress = ShareProgress::silent();
    let plan = share::plan_share_update(
        &code,
        config.clone(),
        &target,
        &ShareOptions::default(),
        &progress,
    )
    .unwrap();
    assert_eq!(plan.meta.files.len(), 2);
    let report = share::receive_share_update(
        &code,
        config,
        &target,
        &ShareOptions {
            deletion: gameup::diff::DeletionOptions {
                keep_files: BTreeSet::new(),
                confirm_delete: true,
            },
            ..ShareOptions::default()
        },
        &progress,
    )
    .unwrap();
    assert_eq!(report.files_written, 2);
    assert_eq!(std::fs::read(target.join("a.txt")).unwrap(), b"hello ");
    assert!(!target.join("skip.txt").exists());

    stopping.store(true, Ordering::Relaxed);
    join.join().unwrap();
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn two_process_cli_share_and_receive_share_code_round_trip() {
    use std::io::{BufRead, BufReader};
    use std::process::{Command, Stdio};

    let _network = network_test_guard();
    let dir = temp_dir("cli");
    let pack = dir.join("pack");
    write_file(&pack, "a.txt", b"alpha");
    write_file(&pack, "sub/b.bin", &pseudo_random(5000, 9));
    write_file(&pack, "skip.txt", b"not shared");
    let port = torrent::pick_free_port().unwrap();
    let bin = env!("CARGO_BIN_EXE_gameup");

    // Sender process prints the share code, then seeds until killed.
    let mut child = Command::new(bin)
        .arg("share")
        .arg(&pack)
        .args(["--exclude", "skip.txt"])
        .args(["--peer-ip", "127.0.0.1", "--port", &port.to_string()])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let stdout = child.stdout.take().unwrap();
    let mut reader = BufReader::new(stdout);
    let mut line = String::new();
    let code_line = loop {
        line.clear();
        let n = reader.read_line(&mut line).unwrap();
        assert!(n > 0, "sender exited before printing a share code");
        if let Some(code) = line.trim().strip_prefix("Share code: ") {
            break code.to_string();
        }
    };
    assert!(code_line.starts_with("gameup://share/1/"));
    let decoded = ShareCode::decode(&code_line).unwrap();
    assert_eq!(decoded.peer(), format!("127.0.0.1:{port}"));

    // Wait until the sender's listen socket accepts connections.
    let addr = decoded.peer().to_string();
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    while std::net::TcpStream::connect(&addr).is_err() {
        assert!(
            std::time::Instant::now() < deadline,
            "sender never began listening on {addr}"
        );
        std::thread::sleep(Duration::from_millis(50));
    }

    let target = dir.join("target");
    let plan = Command::new(bin)
        .args(["plan", "--share-code", &code_line, "--target-dir"])
        .arg(&target)
        .arg("--timeout")
        .arg("20")
        .output()
        .unwrap();
    assert!(
        plan.status.success(),
        "plan failed: {}",
        String::from_utf8_lossy(&plan.stderr)
    );
    let plan_out = String::from_utf8_lossy(&plan.stdout);
    assert!(plan_out.contains("2 file(s) to write"), "{plan_out}");
    assert!(!plan_out.contains("skip.txt"), "{plan_out}");
    assert_eq!(
        plan_out.matches("Plan:").count(),
        1,
        "plan printed twice: {plan_out}"
    );

    let update = Command::new(bin)
        .args(["update", "--share-code", &code_line, "--target-dir"])
        .arg(&target)
        .arg("--timeout")
        .arg("20")
        .arg("--confirm-delete")
        .output()
        .unwrap();
    let _ = child.kill();
    let _ = child.wait();
    assert!(
        update.status.success(),
        "update failed: {}",
        String::from_utf8_lossy(&update.stderr)
    );
    let update_out = String::from_utf8_lossy(&update.stdout);
    assert_eq!(
        update_out.matches("Done:").count(),
        1,
        "report printed twice: {update_out}"
    );
    assert_eq!(std::fs::read(target.join("a.txt")).unwrap(), b"alpha");
    assert_eq!(
        std::fs::read(target.join("sub/b.bin")).unwrap(),
        pseudo_random(5000, 9)
    );
    assert!(!target.join("skip.txt").exists());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn shared_flow_plan_and_run_work_use_share_code_source() {
    use gameup::flow::{
        self, Action, PlanOutcome, RunOutcome, RunRequest, ShareRequest, ShareSessionEvent,
        SourceMode,
    };
    use gameup::updater::{Progress, UpdateEvent};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::mpsc;

    let _network = network_test_guard();
    let dir = temp_dir("flow");
    let pack = dir.join("pack");
    write_file(&pack, "a.txt", b"hello");
    write_file(&pack, "b.bin", &pseudo_random(40_000, 11));
    let port = torrent::pick_free_port().unwrap();
    let req = ShareRequest {
        folder: pack.clone(),
        excluded: BTreeSet::new(),
        piece_size: 16 * 1024,
        port,
        dht: false,
        lsd: false,
        download_limit: 0,
        upload_limit: 0,
        max_connections: 0,
        peer_ip: Some("127.0.0.1".into()),
    };
    let prepared = flow::prepare_share(&req).unwrap();
    let stopping = std::sync::Arc::new(AtomicBool::new(false));
    let stop_thread = stopping.clone();
    let (tx, rx) = mpsc::channel();
    let join = std::thread::spawn(move || {
        let _ = flow::run_share(&prepared, &req, &stop_thread, |event| {
            let _ = tx.send(event);
        });
    });
    let info = loop {
        match rx.recv_timeout(Duration::from_secs(10)).unwrap() {
            ShareSessionEvent::Ready(info) => break info,
            ShareSessionEvent::Status(_) => {}
        }
    };

    let target = dir.join("target");
    let work = dir.join("work");
    let request = RunRequest {
        action: Action::Update,
        source_mode: SourceMode::ShareCode,
        source: info.code.clone(),
        target: target.clone(),
        prefix: None,
        force_reinstall: false,
        manifest: true,
        history: false,
        delete_orphans: true,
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
        include_filters: vec![],
        exclude_filters: vec![],
        expected_sha256: None,
    };
    let events = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let events_plan = events.clone();
    let progress = Progress::new(move |event: &UpdateEvent| {
        events_plan.lock().unwrap().push(event.clone());
    });
    let outcome = flow::plan_work(&request, Some(&work), &progress).unwrap();
    let PlanOutcome::Share(plan) = outcome else {
        panic!("expected a share plan outcome");
    };
    assert_eq!(plan.changed.len(), 2);
    assert!(plan.pieces_needed.len() >= 2);

    let mut request = request;
    request.confirm_delete = true;
    let outcome = flow::run_work(&request, Some(&work), &progress).unwrap();
    let RunOutcome::Share(report) = outcome else {
        panic!("expected a share run outcome");
    };
    assert_eq!(report.files_written, 2);
    assert_eq!(std::fs::read(target.join("a.txt")).unwrap(), b"hello");
    assert!(target.join(".gameup-manifest").exists());
    let view = gameup::progress::share_result_view(&report);
    assert!(view.title.contains("Share update complete"));
    assert!(
        events
            .lock()
            .unwrap()
            .iter()
            .any(|e| matches!(e, UpdateEvent::FileFinished { .. }))
    );

    stopping.store(true, Ordering::Relaxed);
    join.join().unwrap();
    let _ = std::fs::remove_dir_all(&dir);
}
