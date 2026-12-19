use gameup::share::{self, ShareCode, ShareError};
use gameup::torrent::{self, Seeder, TorrentConfig, TorrentSourceSpec};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::time::Duration;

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
        base64_url(
            format!("{{\"name\":\"x\",\"info_hash\":\"{}\"}}", code.info_hash()).as_bytes()
        )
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
