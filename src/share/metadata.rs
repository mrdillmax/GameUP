//! Share session metadata retrieval, validation, and fingerprint checks.

use super::*;
use super::sender::{files_with_offsets, is_safe_share_path};


pub(super) fn start_session(config: &TorrentConfig) -> Result<LtSession, ShareError> {
    std::fs::create_dir_all(&config.save_dir)?;
    Ok(LtSession::new(
        config.listen_port,
        config.enable_dht,
        config.enable_lsd,
        config.enable_upnp,
        crate::lt::NetworkLimits {
            download_limit: config.download_limit,
            upload_limit: config.upload_limit,
            max_connections: config.max_connections,
        },
    )?)
}

/// Operation-private staging directory under `config.save_dir`, removed when
/// the share session is dropped (after libtorrent closes its files).
pub(super) struct ShareStaging {
    pub(super) dir: PathBuf,
}

impl ShareStaging {
    pub(super) fn create(base: &Path) -> Result<Self, ShareError> {
        static NEXT_STAGING: AtomicU64 = AtomicU64::new(0);
        std::fs::create_dir_all(base)?;
        let id = NEXT_STAGING.fetch_add(1, Ordering::Relaxed);
        let dir = base.join(format!(".gameup-share-{}-{id}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir)?;
        Ok(Self { dir })
    }
}

impl Drop for ShareStaging {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// Verified metadata plus an open libtorrent session downloading into
/// operation-private staging. Field order matters: `fetcher` is dropped before
/// `_staging` so libtorrent releases its files before the staging directory is
/// removed.
pub(super) struct ShareSession {
    pub(super) fetcher: PieceFetcher,
    pub(super) meta: TorrentMeta,
    pub(super) _staging: ShareStaging,
}

pub(super) fn add_source(
    session: &mut LtSession,
    spec: &TorrentSourceSpec,
    config: &TorrentConfig,
) -> Result<(), ShareError> {
    match spec {
        TorrentSourceSpec::Bytes(bytes) => {
            session.add_torrent_bytes(bytes, &config.save_dir, false, &config.initial_peers)?
        }
        TorrentSourceSpec::Magnet(uri) => {
            session.add_magnet(uri, &config.save_dir, &config.initial_peers, true)?
        }
    }
    Ok(())
}

/// Wait for metadata only. The session is created with `default_dont_download`
/// for magnets/bytes, so no content pieces are requested here.
pub(super) fn wait_metadata(session: &mut LtSession, timeout: Duration) -> Result<(), ShareError> {
    let deadline = Instant::now() + timeout;
    loop {
        session.tick();
        while session.pop_event().is_some() {}
        let st = session.status();
        if st.error_code != 0 {
            return Err(ShareError::Torrent(TorrentError::Torrent(format!(
                "{} (code {})",
                st.error_msg, st.error_code
            ))));
        }
        if st.has_metadata && st.num_pieces > 0 && st.piece_length > 0 {
            return Ok(());
        }
        if Instant::now() >= deadline {
            return Err(ShareError::Torrent(TorrentError::Timeout(
                timeout,
                "torrent metadata".into(),
            )));
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

pub(super) fn validate_meta(meta: &TorrentMeta) -> Result<(), ShareError> {
    if meta.piece_length == 0 {
        return Err(ShareError::InvalidMetadata(
            "piece length must be positive".into(),
        ));
    }
    if meta.total_size == 0 || meta.num_pieces == 0 {
        return Err(ShareError::InvalidMetadata(
            "torrent must contain non-empty content".into(),
        ));
    }
    if meta.piece_hashes.len() != meta.num_pieces {
        return Err(ShareError::InvalidMetadata(format!(
            "{} piece hashes for {} pieces",
            meta.piece_hashes.len(),
            meta.num_pieces
        )));
    }
    for (index, hash) in meta.piece_hashes.iter().enumerate() {
        if hash.len() != 40 || !hash.chars().all(|c| c.is_ascii_hexdigit()) {
            return Err(ShareError::InvalidMetadata(format!(
                "piece hash {index} is not 40 hex characters"
            )));
        }
    }
    let expected_pieces = meta.total_size.div_ceil(meta.piece_length) as usize;
    if expected_pieces != meta.num_pieces {
        return Err(ShareError::InvalidMetadata(format!(
            "piece count {} does not match total size {} and piece length {}",
            meta.num_pieces, meta.total_size, meta.piece_length
        )));
    }
    let mut seen = HashSet::new();
    let mut offset = 0u64;
    for file in &meta.files {
        if file.offset != offset {
            return Err(ShareError::InvalidMetadata(format!(
                "file '{}' offset {} is not contiguous at {offset}",
                file.path, file.offset
            )));
        }
        if !is_safe_share_path(&file.path) {
            return Err(ShareError::InvalidMetadata(format!(
                "file path '{}' is not a safe relative path",
                file.path
            )));
        }
        if !seen.insert(PathBuf::from(&file.path)) {
            return Err(ShareError::InvalidMetadata(format!(
                "duplicate file path '{}'",
                file.path
            )));
        }
        offset = offset.checked_add(file.size).ok_or_else(|| {
            ShareError::InvalidMetadata("file sizes overflow the torrent layout".into())
        })?;
    }
    if offset != meta.total_size {
        return Err(ShareError::InvalidMetadata(format!(
            "file sizes sum to {offset}, torrent reports {}",
            meta.total_size
        )));
    }
    Ok(())
}

pub(super) fn metadata_from_session(session: &mut LtSession) -> Result<TorrentMeta, ShareError> {
    let no = |what: &str| TorrentError::Torrent(format!("torrent exposes no {what}"));
    let name = session.torrent_name().ok_or_else(|| no("name"))?;
    let info_hash = session.info_hash_hex().ok_or_else(|| no("info-hash"))?;
    let sha256 = session.fingerprint_hex().ok_or_else(|| no("fingerprint"))?;
    let (num_pieces, piece_length, total_size) =
        session.torrent_shape().ok_or_else(|| no("piece layout"))?;
    let piece_hashes = session
        .piece_hashes_hex()
        .ok_or_else(|| no("piece hashes"))?;
    let count = session.num_files().ok_or_else(|| no("file list"))?;

    let prefix = format!("{name}/");
    let mut entries = Vec::with_capacity(count);
    for i in 0..count {
        let full = session
            .file_path(i)
            .ok_or_else(|| TorrentError::Torrent(format!("torrent file {i} has no path")))?;
        let path = if count == 1 && full == name {
            // Single-file torrent (shared archive): the root IS the file.
            full.clone()
        } else {
            full.strip_prefix(&prefix)
                .map(str::to_string)
                .ok_or_else(|| {
                    TorrentError::Torrent(format!(
                        "torrent path '{full}' is outside the shared root '{name}'"
                    ))
                })?
        };
        if !is_safe_share_path(&path) {
            return Err(ShareError::Torrent(TorrentError::Torrent(format!(
                "torrent path '{full}' is not a safe relative path"
            ))));
        }
        let size = session
            .file_size(i)
            .ok_or_else(|| TorrentError::Torrent(format!("torrent file {i} has no size")))?;
        entries.push((path, size));
    }
    let (files, files_total) = files_with_offsets(entries);
    if files_total != total_size {
        return Err(ShareError::Torrent(TorrentError::Torrent(format!(
            "torrent file sizes sum to {files_total}, metadata reports {total_size}"
        ))));
    }

    let meta = TorrentMeta {
        name,
        info_hash,
        sha256,
        piece_length,
        num_pieces,
        total_size,
        files,
        piece_hashes,
    };
    validate_meta(&meta)?;
    Ok(meta)
}

/// Open a temporary session and wait for the torrent metadata only. Content
/// pieces are never requested in this session.
pub fn fetch_metadata(
    spec: TorrentSourceSpec,
    config: TorrentConfig,
) -> Result<TorrentMeta, ShareError> {
    let mut session = start_session(&config)?;
    add_source(&mut session, &spec, &config)?;
    wait_metadata(&mut session, config.timeout)?;
    metadata_from_session(&mut session)
}

/// Open a session for a share code, fetch metadata, and validate the code's
/// info-hash and fingerprint before returning the still-open session. Content
/// pieces remain unselected.
pub(super) fn open_share_session(
    code: &ShareCode,
    config: &TorrentConfig,
) -> Result<ShareSession, ShareError> {
    let staging = ShareStaging::create(&config.save_dir)?;
    let mut staging_config = config.clone();
    staging_config.save_dir = staging.dir.clone();
    let spec = TorrentSourceSpec::Magnet(code.magnet());
    let mut session = start_session(&staging_config)?;
    add_source(&mut session, &spec, &staging_config)?;
    wait_metadata(&mut session, config.timeout)?;
    let meta = metadata_from_session(&mut session)?;
    code.verify_metadata(&meta)?;
    let fetcher = PieceFetcher::new(
        session,
        meta.piece_length,
        meta.num_pieces,
        meta.total_size,
        config.timeout,
    );
    Ok(ShareSession {
        fetcher,
        meta,
        _staging: staging,
    })
}

/// Fetch share metadata from the peer named in `code` and verify the code's
/// info-hash and SHA-256 fingerprint before returning. No content is
/// downloaded and no target directory is touched.
pub fn fetch_share_metadata(
    code: &ShareCode,
    config: TorrentConfig,
) -> Result<TorrentMeta, ShareError> {
    let session = open_share_session(code, &config)?;
    Ok(session.meta)
}

pub(super) fn emit_metadata(progress: &ShareProgress, meta: &TorrentMeta) {
    progress.emit(&ShareEvent::Metadata {
        name: meta.name.clone(),
        info_hash: meta.info_hash.clone(),
        sha256: meta.sha256.clone(),
        files: meta.files.len(),
        total_size: meta.total_size,
        piece_length: meta.piece_length,
        num_pieces: meta.num_pieces,
    });
}

