//! P2P sharing primitives (SPEC C8): share a folder directly as one
//! multi-file torrent built from its selected files (exclusions omitted), a
//! one-line copyable share code, and receiver metadata retrieval with
//! fingerprint verification.

use crate::diff;
use crate::lt::{self, LtError, LtSession};
use crate::torrent::{TorrentConfig, TorrentError, TorrentSourceSpec};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::net::SocketAddr;
use std::path::{Component, Path, PathBuf};
use std::time::{Duration, Instant};

/// Prefix of every share code (`gameup://share/<version>/<payload>`).
pub const SHARE_PREFIX: &str = "gameup://share/";
/// Current share code payload version.
pub const SHARE_VERSION: u8 = 1;

#[derive(Debug, thiserror::Error)]
pub enum ShareError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("libtorrent backend error: {0}")]
    Backend(#[from] LtError),
    #[error(transparent)]
    Torrent(#[from] TorrentError),
    #[error("no files selected to share (every file is excluded or the folder is empty)")]
    NoFiles,
    #[error("cannot share {0}")]
    InvalidFolder(String),
    #[error("cannot share {0}: unsupported or non-UTF-8 file name")]
    UnsupportedEntry(String),
    #[error("share code must start with {SHARE_PREFIX}<version>/")]
    InvalidPrefix,
    #[error("unsupported share code version {0}")]
    UnsupportedVersion(u8),
    #[error("invalid share code payload: {0}")]
    Payload(String),
    #[error("invalid share code field `{field}`: {reason}")]
    InvalidField {
        field: &'static str,
        reason: String,
    },
    #[error("share code info-hash {expected} does not match the torrent metadata ({actual})")]
    InfoHashMismatch { expected: String, actual: String },
    #[error("share code SHA-256 {expected} does not match the torrent metadata ({actual})")]
    FingerprintMismatch { expected: String, actual: String },
}

/// One file in a shared layout. `path` is relative to the shared root folder
/// (or the file name itself for a single-file torrent).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileMeta {
    pub path: String,
    pub offset: u64,
    pub size: u64,
}

/// Metadata of a shared torrent before any content is downloaded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TorrentMeta {
    pub name: String,
    pub info_hash: String,
    pub sha256: String,
    pub piece_length: u64,
    pub num_pieces: usize,
    pub total_size: u64,
    pub files: Vec<FileMeta>,
    pub piece_hashes: Vec<String>,
}

/// Result of building a torrent for a folder share.
#[derive(Debug, Clone)]
pub struct TorrentBuild {
    pub torrent: Vec<u8>,
    pub meta: TorrentMeta,
}

/// One-line copyable share code carrying the info needed to reach a share.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShareCode {
    name: String,
    info_hash: String,
    peer: String,
    sha256: String,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct SharePayload {
    #[serde(default)]
    name: String,
    #[serde(default)]
    info_hash: String,
    #[serde(default)]
    peer: String,
    #[serde(default)]
    sha256: String,
}

fn field_error(field: &'static str, reason: impl Into<String>) -> ShareError {
    ShareError::InvalidField {
        field,
        reason: reason.into(),
    }
}

fn normalize_hex(field: &'static str, value: &str, len: usize) -> Result<String, ShareError> {
    if value.len() != len || !value.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err(field_error(
            field,
            format!("expected {len} hex characters"),
        ));
    }
    Ok(value.to_ascii_lowercase())
}

impl ShareCode {
    pub fn new(name: &str, info_hash: &str, peer: &str, sha256: &str) -> Result<Self, ShareError> {
        if name.trim().is_empty() {
            return Err(field_error("name", "must not be empty"));
        }
        let info_hash = normalize_hex("info_hash", info_hash, 40)?;
        let sha256 = normalize_hex("sha256", sha256, 64)?;
        let parsed: SocketAddr = peer
            .parse()
            .map_err(|e| field_error("peer", format!("expected IP:port ({e})")))?;
        Ok(Self {
            name: name.to_string(),
            info_hash,
            peer: parsed.to_string(),
            sha256,
        })
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn info_hash(&self) -> &str {
        &self.info_hash
    }

    pub fn peer(&self) -> &str {
        &self.peer
    }

    pub fn sha256(&self) -> &str {
        &self.sha256
    }

    pub fn encode(&self) -> String {
        let payload = SharePayload {
            name: self.name.clone(),
            info_hash: self.info_hash.clone(),
            peer: self.peer.clone(),
            sha256: self.sha256.clone(),
        };
        let json = serde_json::to_vec(&payload).expect("share payload serializes");
        format!(
            "{SHARE_PREFIX}{SHARE_VERSION}/{}",
            URL_SAFE_NO_PAD.encode(json)
        )
    }

    pub fn decode(text: &str) -> Result<Self, ShareError> {
        let rest = text
            .trim()
            .strip_prefix(SHARE_PREFIX)
            .ok_or(ShareError::InvalidPrefix)?;
        let (version_text, payload_b64) = rest.split_once('/').ok_or(ShareError::InvalidPrefix)?;
        let version: u8 = version_text
            .parse()
            .map_err(|_| ShareError::InvalidPrefix)?;
        if version != SHARE_VERSION {
            return Err(ShareError::UnsupportedVersion(version));
        }
        let bytes = URL_SAFE_NO_PAD
            .decode(payload_b64)
            .map_err(|e| ShareError::Payload(e.to_string()))?;
        let payload: SharePayload =
            serde_json::from_slice(&bytes).map_err(|e| ShareError::Payload(e.to_string()))?;
        Self::new(
            &payload.name,
            &payload.info_hash,
            &payload.peer,
            &payload.sha256,
        )
    }

    /// Magnet URI for obtaining the torrent metadata from `peer`.
    pub fn magnet(&self) -> String {
        format!(
            "magnet:?xt=urn:btih:{}&dn={}&x.pe={}",
            self.info_hash,
            percent_encode(&self.name),
            self.peer
        )
    }

    /// Check fetched metadata against the share code's identity before any
    /// target directory is touched.
    pub fn verify_metadata(&self, meta: &TorrentMeta) -> Result<(), ShareError> {
        if self.info_hash != meta.info_hash {
            return Err(ShareError::InfoHashMismatch {
                expected: self.info_hash.clone(),
                actual: meta.info_hash.clone(),
            });
        }
        if self.sha256 != meta.sha256 {
            return Err(ShareError::FingerprintMismatch {
                expected: self.sha256.clone(),
                actual: meta.sha256.clone(),
            });
        }
        Ok(())
    }
}

fn percent_encode(value: &str) -> String {
    let mut out = String::new();
    for b in value.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// Build one multi-file v1 torrent for `folder`, omitting `excluded` entries.
///
/// `excluded` holds paths relative to `folder`; an excluded directory removes
/// its whole subtree. Entries are normalized (`./`, duplicate/trailing
/// separators, `\`) before matching. Symlinks and special files are skipped.
/// A non-zero `piece_size` fixes the piece length; zero lets libtorrent choose.
pub fn build_folder_torrent(
    folder: &Path,
    excluded: &BTreeSet<PathBuf>,
    piece_size: u32,
) -> Result<TorrentBuild, ShareError> {
    let meta = std::fs::metadata(folder)?;
    if !meta.is_dir() {
        return Err(ShareError::InvalidFolder(format!(
            "{} is not a directory",
            folder.display()
        )));
    }
    let name = folder
        .file_name()
        .and_then(|n| n.to_str())
        .filter(|n| !n.is_empty())
        .ok_or_else(|| ShareError::InvalidFolder(format!("{}", folder.display())))?
        .to_string();

    let excluded_norm: BTreeSet<PathBuf> = excluded
        .iter()
        .filter_map(|p| normalize_relative(p))
        .collect();
    let mut collected = Vec::new();
    walk_folder(folder, Path::new(""), &excluded_norm, &mut collected)?;
    if collected.is_empty() {
        return Err(ShareError::NoFiles);
    }
    collected.sort_by(|a, b| a.0.cmp(&b.0));

    let rel_paths: Vec<String> = collected.iter().map(|(rel, _)| format!("{name}/{rel}")).collect();
    let base_dir = folder
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let torrent = lt::create_torrent_from_files(base_dir, &rel_paths, piece_size)?;

    let info_hash = lt::torrent_info_hash_hex(&torrent)?;
    let sha256 = lt::torrent_fingerprint_hex(&torrent)?;
    let (num_pieces, piece_length, total_size) = lt::torrent_shape(&torrent)?;
    let piece_hashes = lt::torrent_piece_hashes_hex(&torrent)?;
    let (files, files_total) = files_with_offsets(collected);
    if files_total != total_size {
        return Err(ShareError::Backend(LtError::Message(format!(
            "torrent size mismatch: files sum to {files_total}, torrent reports {total_size}"
        ))));
    }

    Ok(TorrentBuild {
        torrent,
        meta: TorrentMeta {
            name,
            info_hash,
            sha256,
            piece_length,
            num_pieces,
            total_size,
            files,
            piece_hashes,
        },
    })
}

/// Normalize an exclusion path so `./x`, `x/`, `a\\b` and `a/b` all match.
/// Traversal components cannot name anything inside the folder and are ignored.
fn normalize_relative(path: &Path) -> Option<PathBuf> {
    let text = path.to_string_lossy().replace('\\', "/");
    let mut out = PathBuf::new();
    for part in text.split('/') {
        if part.is_empty() || part == "." {
            continue;
        }
        if part == ".." {
            return None;
        }
        out.push(part);
    }
    if out.as_os_str().is_empty() {
        None
    } else {
        Some(out)
    }
}

fn walk_folder(
    dir: &Path,
    rel_dir: &Path,
    excluded: &BTreeSet<PathBuf>,
    out: &mut Vec<(String, u64)>,
) -> Result<(), ShareError> {
    let mut entries: Vec<_> = std::fs::read_dir(dir)?.collect::<Result<Vec<_>, _>>()?;
    entries.sort_by_key(|e| e.file_name());
    for entry in entries {
        let file_name = entry.file_name();
        let rel_path = if rel_dir.as_os_str().is_empty() {
            PathBuf::from(&file_name)
        } else {
            rel_dir.join(&file_name)
        };
        if excluded.contains(&rel_path) {
            continue;
        }
        let file_type = std::fs::symlink_metadata(entry.path())?.file_type();
        if file_type.is_dir() {
            walk_folder(&entry.path(), &rel_path, excluded, out)?;
        } else if file_type.is_file() {
            let size = entry.metadata()?.len();
            let rel = rel_path
                .to_str()
                .ok_or_else(|| ShareError::UnsupportedEntry(entry.path().display().to_string()))?;
            out.push((rel.to_string(), size));
        }
    }
    Ok(())
}

/// Assign cumulative offsets to `(path, size)` entries, returning the files and
/// their summed size.
fn files_with_offsets(entries: impl IntoIterator<Item = (String, u64)>) -> (Vec<FileMeta>, u64) {
    let mut offset = 0u64;
    let files = entries
        .into_iter()
        .map(|(path, size)| {
            let file = FileMeta {
                path,
                offset,
                size,
            };
            offset += size;
            file
        })
        .collect();
    (files, offset)
}

/// Safe relative path check for torrent-supplied metadata: no absolute or
/// drive paths, no backslashes, no `.`/`..`/empty components.
fn is_safe_share_path(path: &str) -> bool {
    if path.is_empty() || path.contains('\\') || path.contains(':') {
        return false;
    }
    if path.split('/').any(|c| c.is_empty() || c == "." || c == "..") {
        return false;
    }
    diff::is_safe_relative_path(Path::new(path))
        && Path::new(path)
            .components()
            .all(|c| matches!(c, Component::Normal(_)))
}

/// Open a temporary session and wait for the torrent metadata only. Content
/// pieces are never requested in this session.
pub fn fetch_metadata(
    spec: TorrentSourceSpec,
    config: TorrentConfig,
) -> Result<TorrentMeta, ShareError> {
    std::fs::create_dir_all(&config.save_dir)?;
    let mut session = LtSession::new(
        config.listen_port,
        config.enable_dht,
        config.enable_lsd,
        config.enable_upnp,
    )?;
    match &spec {
        TorrentSourceSpec::Bytes(bytes) => {
            session.add_torrent_bytes(bytes, &config.save_dir, false, &config.initial_peers)?
        }
        TorrentSourceSpec::Magnet(uri) => session.add_magnet(
            uri,
            &config.save_dir,
            &config.initial_peers,
            true,
        )?,
    }

    let deadline = Instant::now() + config.timeout;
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
            break;
        }
        if Instant::now() >= deadline {
            return Err(ShareError::Torrent(TorrentError::Timeout(
                config.timeout,
                "torrent metadata".into(),
            )));
        }
        std::thread::sleep(Duration::from_millis(20));
    }

    let no = |what: &str| TorrentError::Torrent(format!("torrent exposes no {what}"));
    let name = session.torrent_name().ok_or_else(|| no("name"))?;
    let info_hash = session.info_hash_hex().ok_or_else(|| no("info-hash"))?;
    let sha256 = session.fingerprint_hex().ok_or_else(|| no("fingerprint"))?;
    let (num_pieces, piece_length, total_size) =
        session.torrent_shape().ok_or_else(|| no("piece layout"))?;
    let piece_hashes = session.piece_hashes_hex().ok_or_else(|| no("piece hashes"))?;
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
            full.strip_prefix(&prefix).map(str::to_string).ok_or_else(|| {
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

    Ok(TorrentMeta {
        name,
        info_hash,
        sha256,
        piece_length,
        num_pieces,
        total_size,
        files,
        piece_hashes,
    })
}

/// Fetch share metadata from the peer named in `code` and verify the code's
/// info-hash and SHA-256 fingerprint before returning. No content is
/// downloaded and no target directory is touched.
pub fn fetch_share_metadata(
    code: &ShareCode,
    config: TorrentConfig,
) -> Result<TorrentMeta, ShareError> {
    let meta = fetch_metadata(TorrentSourceSpec::Magnet(code.magnet()), config)?;
    code.verify_metadata(&meta)?;
    Ok(meta)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn share_paths_reject_traversal_and_windows_escapes() {
        for good in ["a.txt", "sub/b.bin", "deep/dir/file name.bin"] {
            assert!(is_safe_share_path(good), "{good} should be safe");
        }
        for bad in [
            "",
            "/abs/path",
            "../escape",
            "sub/../../escape",
            "./dot",
            "a//b",
            "a\\..\\escape",
            "C:/evil",
            "sub/./x",
        ] {
            assert!(!is_safe_share_path(bad), "{bad} should be rejected");
        }
    }

    #[test]
    fn exclusion_normalization_handles_dots_slashes_and_backslashes() {
        assert_eq!(
            normalize_relative(Path::new("./sub/")),
            Some(PathBuf::from("sub"))
        );
        assert_eq!(
            normalize_relative(Path::new("a\\b.txt")),
            Some(PathBuf::from("a/b.txt"))
        );
        assert_eq!(normalize_relative(Path::new("../outside")), None);
        assert_eq!(normalize_relative(Path::new("./")), None);
    }
}
