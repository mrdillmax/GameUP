//! P2P sharing primitives (SPEC C8): share a folder directly as one
//! multi-file torrent built from its selected files (exclusions omitted), a
//! one-line copyable share code, and receiver metadata retrieval with
//! fingerprint verification.

use crate::diff;
use crate::disk::{self, DiskAccounting, DiskBudgetError, DiskBudgetOptions, SpaceOp};
use crate::history::{self, HistoryOptions};
use crate::lt::{self, LtError, LtSession};
use crate::manifest::{InstallManifest, ManifestEntry, ManifestError};
use crate::torrent::{PieceFetcher, TorrentConfig, TorrentError, TorrentSourceSpec};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashSet};
use std::fs::File;
use std::io::{ErrorKind, Read, Seek, SeekFrom, Write};
use std::net::{IpAddr, SocketAddr, UdpSocket};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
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
    #[error("diff error: {0}")]
    Diff(#[from] diff::DiffError),
    #[error("no files selected to share (every file is excluded or the folder is empty)")]
    NoFiles,
    #[error(
        "cannot share {0}: all selected files are empty (BitTorrent metadata needs at least \
         one non-empty file)"
    )]
    EmptyContent(String),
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
    InvalidField { field: &'static str, reason: String },
    #[error("share code info-hash {expected} does not match the torrent metadata ({actual})")]
    InfoHashMismatch { expected: String, actual: String },
    #[error("share code SHA-256 {expected} does not match the torrent metadata ({actual})")]
    FingerprintMismatch { expected: String, actual: String },
    #[error(transparent)]
    DeletionNotConfirmed(#[from] diff::DeletionNotConfirmed),
    #[error(transparent)]
    DiskBudget(#[from] DiskBudgetError),
    #[error(transparent)]
    Manifest(#[from] ManifestError),
    #[error(transparent)]
    History(#[from] history::HistoryError),
    #[error("local piece {piece} changed after planning and no longer matches the shared content")]
    LocalPieceChanged { piece: usize },
    #[error("failed to write '{path}': {message}")]
    FileFailed { path: PathBuf, message: String },
    #[error("unsafe path in deletion list: '{0}'")]
    UnsafeDeletePath(PathBuf),
    #[error("refusing path that traverses a symlink or non-directory parent: '{0}'")]
    UnsafePath(PathBuf),
    #[error("torrent metadata is inconsistent: {0}")]
    InvalidMetadata(String),
    #[error(
        "piece {piece} failed verification: expected {expected_len} bytes with SHA-1 \
         {expected_hash}, got {actual_len} bytes with SHA-1 {actual_hash}"
    )]
    CorruptPiece {
        piece: usize,
        expected_len: u64,
        actual_len: usize,
        expected_hash: String,
        actual_hash: String,
    },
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

/// One selectable entry in a folder's share tree. All entries are selected
/// (shared) by default; unchecking an entry excludes it from the torrent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShareEntry {
    /// Path relative to the shared folder.
    pub path: String,
    pub is_dir: bool,
    pub size: u64,
}

/// Result of building a torrent for a folder share.
#[derive(Debug, Clone)]
pub struct TorrentBuild {
    pub torrent: Vec<u8>,
    pub meta: TorrentMeta,
}

/// User choices for applying a received share.
#[derive(Debug, Clone)]
pub struct ShareOptions {
    /// C4 confirmation and keep-selection for local files absent from the
    /// shared file list.
    pub deletion: diff::DeletionOptions,
    /// Whether local files absent from the share are considered for deletion
    /// (C4 default: true). Disabling it keeps every local extra untouched.
    pub delete_orphans: bool,
    /// Optional opt-in manifest mode: record installed files in
    /// `.gameup-manifest` (off by default).
    pub use_manifest: bool,
    /// Optional opt-in rollback history (off by default).
    pub history: HistoryOptions,
    /// C5 disk-space accounting and low-space mode options.
    pub disk: DiskBudgetOptions,
}

impl Default for ShareOptions {
    fn default() -> Self {
        Self {
            deletion: diff::DeletionOptions::default(),
            delete_orphans: true,
            use_manifest: false,
            history: HistoryOptions::default(),
            disk: DiskBudgetOptions::default(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShareChangeReason {
    /// The local file does not exist (or is not a regular file).
    Missing,
    /// The local file's size differs from the shared entry.
    SizeMismatch,
    /// The local file has the shared size but overlaps at least one piece
    /// whose local hash differs. It is compared against the downloaded bytes
    /// before writing, so a neighbor sharing a mismatched piece is not
    /// rewritten when its own bytes are already correct.
    ContentMismatch,
}

/// One file that may need to be written by a share update.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShareFileChange {
    pub path: PathBuf,
    pub size: u64,
    pub old_size: u64,
    pub reason: ShareChangeReason,
    /// Index into [`TorrentMeta::files`].
    pub file_index: usize,
}

/// Receiver plan computed after validating the share code fingerprint: local
/// files are compared through piece hashes over the exact shared layout.
#[derive(Debug, Clone)]
pub struct SharePlan {
    pub meta: TorrentMeta,
    pub changed: Vec<ShareFileChange>,
    pub unchanged_count: usize,
    /// Files scheduled for deletion after `keep_files` was applied.
    pub delete_list: diff::DeleteList,
    /// Local files absent from the share that the user chose to keep.
    pub kept_files: Vec<PathBuf>,
    /// Piece indices that are missing or differ locally and must be fetched.
    pub pieces_needed: Vec<usize>,
    /// Pieces whose expected hash already matches the local files.
    pub pieces_reused: usize,
    /// Sum of the on-wire sizes of [`Self::pieces_needed`].
    pub bytes_to_download: u64,
    /// Sum of the sizes of candidate changed files (upper bound until
    /// same-size candidates are verified against downloaded bytes).
    pub bytes_to_write: u64,
    /// Disk space needed on the target filesystem for the chosen mode.
    pub required_disk_bytes: u64,
    /// Net permanent and temporary peak disk usage for this plan.
    pub disk_accounting: DiskAccounting,
    /// Work/staging bytes on the target filesystem during the update.
    pub work_disk_bytes: u64,
    /// Whether optional rollback history is enabled for this plan.
    pub history_enabled: bool,
    /// Bytes enabling rollback history would store (exposed before use).
    pub history_bytes: u64,
    /// Free bytes on the filesystem containing the target directory.
    pub free_disk_bytes: Option<u64>,
    /// Total size of the filesystem containing the target directory.
    pub disk_total_bytes: Option<u64>,
}

impl SharePlan {
    pub fn delete_files(&self) -> Vec<PathBuf> {
        self.delete_list.files.clone()
    }
}

#[derive(Debug, Clone)]
pub struct ShareUpdateReport {
    pub plan: SharePlan,
    pub files_written: usize,
    pub files_skipped: usize,
    pub files_deleted: usize,
    pub files_kept: Vec<PathBuf>,
    pub bytes_written: u64,
    pub pieces_downloaded: usize,
    pub piece_bytes_downloaded: u64,
    pub payload_download: i64,
}

#[derive(Debug, Clone)]
pub enum ShareEvent {
    Metadata {
        name: String,
        info_hash: String,
        sha256: String,
        files: usize,
        total_size: u64,
        piece_length: u64,
        num_pieces: usize,
    },
    Plan(SharePlan),
    DeletionWarning {
        files: Vec<PathBuf>,
    },
    FileStarted {
        index: usize,
        total: usize,
        path: PathBuf,
        size: u64,
    },
    FileFinished {
        index: usize,
        total: usize,
        path: PathBuf,
        size: u64,
    },
    FileDeleted {
        path: PathBuf,
    },
    FileKept {
        path: PathBuf,
    },
    Complete(ShareUpdateReport),
}

type ShareCallback = dyn FnMut(&ShareEvent) + Send;

/// Thread-safe progress callback for share metadata, plans, file writes, and
/// deletions. Mirrors the updater's UI-agnostic progress pattern.
#[derive(Clone)]
pub struct ShareProgress(Arc<Mutex<ShareCallback>>);

impl ShareProgress {
    pub fn new<F: FnMut(&ShareEvent) + Send + 'static>(f: F) -> Self {
        Self(Arc::new(Mutex::new(f)))
    }

    pub fn silent() -> Self {
        Self::new(|_| {})
    }

    pub fn emit(&self, event: &ShareEvent) {
        if let Ok(mut guard) = self.0.lock() {
            (guard)(event);
        }
    }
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
        return Err(field_error(field, format!("expected {len} hex characters")));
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
    let mut walked = Vec::new();
    walk_folder_entries(folder, Path::new(""), &excluded_norm, false, &mut walked)?;
    let mut collected: Vec<(String, u64)> = walked
        .into_iter()
        .filter(|entry| !entry.is_dir)
        .map(|entry| (entry.path, entry.size))
        .collect();
    if collected.is_empty() {
        return Err(ShareError::NoFiles);
    }
    if collected.iter().map(|(_, size)| *size).sum::<u64>() == 0 {
        return Err(ShareError::EmptyContent(folder.display().to_string()));
    }
    collected.sort_by(|a, b| a.0.cmp(&b.0));

    let rel_paths: Vec<String> = collected
        .iter()
        .map(|(rel, _)| format!("{name}/{rel}"))
        .collect();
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

/// List the selectable file/folder tree of `folder` in walk order, with all
/// entries selected by default. Symlinks and special files are skipped.
pub fn list_folder_entries(folder: &Path) -> Result<Vec<ShareEntry>, ShareError> {
    let meta = std::fs::metadata(folder)?;
    if !meta.is_dir() {
        return Err(ShareError::InvalidFolder(format!(
            "{} is not a directory",
            folder.display()
        )));
    }
    let mut out = Vec::new();
    walk_folder_entries(folder, Path::new(""), &BTreeSet::new(), true, &mut out)?;
    Ok(out)
}

/// Shared deterministic folder walker in name order. Skips excluded paths
/// (and their subtrees), symlinks, and special files.
fn walk_folder_entries(
    dir: &Path,
    rel_dir: &Path,
    excluded: &BTreeSet<PathBuf>,
    include_dirs: bool,
    out: &mut Vec<ShareEntry>,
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
        let rel = rel_path
            .to_str()
            .ok_or_else(|| ShareError::UnsupportedEntry(entry.path().display().to_string()))?
            .to_string();
        if file_type.is_dir() {
            if include_dirs {
                out.push(ShareEntry {
                    path: rel,
                    is_dir: true,
                    size: 0,
                });
            }
            walk_folder_entries(&entry.path(), &rel_path, excluded, include_dirs, out)?;
        } else if file_type.is_file() {
            let size = entry.metadata()?.len();
            out.push(ShareEntry {
                path: rel,
                is_dir: false,
                size,
            });
        }
    }
    Ok(())
}

/// Identity of a folder share as shown to the sender: every field of the
/// share code plus the selected content summary.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShareInfo {
    pub name: String,
    pub code: String,
    pub info_hash: String,
    pub sha256: String,
    pub peer: String,
    pub files: usize,
    pub total_size: u64,
    pub piece_length: u64,
    pub num_pieces: usize,
}

/// A folder share built and addressed, ready to seed.
#[derive(Debug, Clone)]
pub struct PreparedShare {
    pub folder: PathBuf,
    pub build: TorrentBuild,
    pub info: ShareInfo,
}

/// Pick a local IPv4 address for the share code: an explicit `peer_ip` wins,
/// otherwise the route-selected local address, falling back to loopback.
pub fn resolve_peer_ip(peer_ip: Option<&str>) -> Result<IpAddr, ShareError> {
    if let Some(raw) = peer_ip {
        return raw.parse::<IpAddr>().map_err(|e| ShareError::InvalidField {
            field: "peer_ip",
            reason: format!("expected an IP address ({e})"),
        });
    }
    let socket = UdpSocket::bind("0.0.0.0:0").ok();
    let detected = socket.and_then(|socket| {
        socket.connect("8.8.8.8:80").ok()?;
        socket.local_addr().ok().map(|addr| addr.ip())
    });
    Ok(detected.unwrap_or(IpAddr::V4(std::net::Ipv4Addr::LOCALHOST)))
}

/// Build the folder torrent and one-line share code for the selected files.
/// `excluded` entries (relative paths) are omitted from the torrent entirely.
/// `port` is the TCP port the sender will listen on; `peer_ip` overrides the
/// address written into the share code (e.g. a ZeroTier/LAN IP).
pub fn build_share(
    folder: &Path,
    excluded: &BTreeSet<PathBuf>,
    piece_size: u32,
    port: u16,
    peer_ip: Option<&str>,
) -> Result<PreparedShare, ShareError> {
    let build = build_folder_torrent(folder, excluded, piece_size)?;
    let ip = resolve_peer_ip(peer_ip)?;
    let peer = SocketAddr::new(ip, port).to_string();
    let code = ShareCode::new(
        &build.meta.name,
        &build.meta.info_hash,
        &peer,
        &build.meta.sha256,
    )?;
    let info = ShareInfo {
        name: build.meta.name.clone(),
        code: code.encode(),
        info_hash: code.info_hash().to_string(),
        sha256: code.sha256().to_string(),
        peer: code.peer().to_string(),
        files: build.meta.files.len(),
        total_size: build.meta.total_size,
        piece_length: build.meta.piece_length,
        num_pieces: build.meta.num_pieces,
    };
    Ok(PreparedShare {
        folder: folder.to_path_buf(),
        build,
        info,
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

/// Assign cumulative offsets to `(path, size)` entries, returning the files and
/// their summed size.
fn files_with_offsets(entries: impl IntoIterator<Item = (String, u64)>) -> (Vec<FileMeta>, u64) {
    let mut offset = 0u64;
    let files = entries
        .into_iter()
        .map(|(path, size)| {
            let file = FileMeta { path, offset, size };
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
    if path
        .split('/')
        .any(|c| c.is_empty() || c == "." || c == "..")
    {
        return false;
    }
    diff::is_safe_relative_path(Path::new(path))
        && Path::new(path)
            .components()
            .all(|c| matches!(c, Component::Normal(_)))
}

fn start_session(config: &TorrentConfig) -> Result<LtSession, ShareError> {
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
struct ShareStaging {
    dir: PathBuf,
}

impl ShareStaging {
    fn create(base: &Path) -> Result<Self, ShareError> {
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
struct ShareSession {
    fetcher: PieceFetcher,
    meta: TorrentMeta,
    _staging: ShareStaging,
}

fn add_source(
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
fn wait_metadata(session: &mut LtSession, timeout: Duration) -> Result<(), ShareError> {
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

fn validate_meta(meta: &TorrentMeta) -> Result<(), ShareError> {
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

fn metadata_from_session(session: &mut LtSession) -> Result<TorrentMeta, ShareError> {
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
fn open_share_session(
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

fn emit_metadata(progress: &ShareProgress, meta: &TorrentMeta) {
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

fn piece_len(meta: &TorrentMeta, piece: usize) -> u64 {
    let start = piece as u64 * meta.piece_length;
    (meta.total_size - start).min(meta.piece_length)
}

fn file_piece_range(file: &FileMeta, piece_length: u64) -> std::ops::Range<usize> {
    if file.size == 0 {
        return 0..0;
    }
    let first = (file.offset / piece_length) as usize;
    let last = ((file.offset + file.size - 1) / piece_length) as usize;
    first..last + 1
}

/// Metadata of an existing regular local file (not a directory or symlink).
/// Missing paths and non-directory parents count as absent.
fn local_regular_metadata(path: &Path) -> Result<Option<std::fs::Metadata>, ShareError> {
    match std::fs::symlink_metadata(path) {
        Ok(metadata) if metadata.file_type().is_file() && !metadata.file_type().is_symlink() => {
            Ok(Some(metadata))
        }
        Ok(_) => Ok(None),
        Err(err) if matches!(err.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => {
            Ok(None)
        }
        Err(err) => Err(ShareError::Io(err)),
    }
}

/// Fill `buf` with the local bytes covering one whole piece, or return false
/// if any overlapping file is missing, non-regular, or too short.
fn read_local_piece_if_complete(
    meta: &TorrentMeta,
    target: &Path,
    piece: usize,
    buf: &mut [u8],
) -> Result<bool, ShareError> {
    let start = piece as u64 * meta.piece_length;
    let end = start + buf.len() as u64;
    let mut pos = start;
    let mut written = 0usize;
    let mut file_index = 0usize;
    while file_index < meta.files.len()
        && meta.files[file_index].offset + meta.files[file_index].size <= pos
    {
        file_index += 1;
    }
    while pos < end {
        let Some(file) = meta.files.get(file_index) else {
            return Ok(false);
        };
        if file.size == 0 {
            file_index += 1;
            continue;
        }
        let file_end = file.offset + file.size;
        if file_end <= pos {
            file_index += 1;
            continue;
        }
        if file.offset > pos {
            return Ok(false);
        }
        let take = (file_end.min(end) - pos) as usize;
        let path = target.join(&file.path);
        if local_regular_metadata(&path)?.is_none() {
            return Ok(false);
        }
        let mut source = match File::open(&path) {
            Ok(file) => file,
            Err(err) if matches!(err.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => {
                return Ok(false);
            }
            Err(err) => return Err(ShareError::Io(err)),
        };
        source.seek(SeekFrom::Start(pos - file.offset))?;
        if let Err(err) = source.read_exact(&mut buf[written..written + take]) {
            if err.kind() == ErrorKind::UnexpectedEof {
                return Ok(false);
            }
            return Err(ShareError::Io(err));
        }
        written += take;
        pos += take as u64;
        if pos == file_end {
            file_index += 1;
        }
    }
    Ok(written == buf.len())
}

/// Hash local files piece by piece in the shared layout and return, per
/// piece, whether the bytes already on disk match the expected piece hash.
fn local_piece_matches(meta: &TorrentMeta, target: &Path) -> Result<Vec<bool>, ShareError> {
    let mut matched = vec![false; meta.num_pieces];
    let mut buf = Vec::new();
    for piece in 0..meta.num_pieces {
        buf.resize(piece_len(meta, piece) as usize, 0);
        if !read_local_piece_if_complete(meta, target, piece, &mut buf)? {
            continue;
        }
        let digest = lt::sha1_hex(&buf)?;
        matched[piece] = digest.eq_ignore_ascii_case(&meta.piece_hashes[piece]);
    }
    Ok(matched)
}

struct PlanWithLocalMatches {
    plan: SharePlan,
    local_match: Vec<bool>,
}

fn history_changed_paths(changed: &[ShareFileChange], use_manifest: bool) -> Vec<PathBuf> {
    let mut paths: Vec<PathBuf> = changed.iter().map(|change| change.path.clone()).collect();
    if use_manifest {
        paths.push(PathBuf::from(crate::manifest::MANIFEST_FILENAME));
    }
    paths
}

fn plan_with_local_matches(
    meta: TorrentMeta,
    target: &Path,
    options: &ShareOptions,
    progress: &ShareProgress,
    work_dir: Option<&Path>,
) -> Result<PlanWithLocalMatches, ShareError> {
    let local_match = local_piece_matches(&meta, target)?;
    let mut changed = Vec::new();
    let mut unchanged_count = 0usize;

    for (file_index, file) in meta.files.iter().enumerate() {
        let rel = PathBuf::from(&file.path);
        let local = local_regular_metadata(&target.join(&rel))?;
        let (reason, old_size) = match local {
            Some(local) => {
                let old_size = local.len();
                if old_size != file.size {
                    (Some(ShareChangeReason::SizeMismatch), old_size)
                } else if file_piece_range(file, meta.piece_length).all(|p| local_match[p]) {
                    (None, old_size)
                } else {
                    (Some(ShareChangeReason::ContentMismatch), old_size)
                }
            }
            None => (Some(ShareChangeReason::Missing), 0),
        };
        match reason {
            Some(reason) => changed.push(ShareFileChange {
                path: rel,
                size: file.size,
                old_size,
                reason,
                file_index,
            }),
            None => unchanged_count += 1,
        }
    }

    let pieces_needed: Vec<usize> = local_match
        .iter()
        .enumerate()
        .filter_map(|(piece, &matched)| (!matched).then_some(piece))
        .collect();
    let bytes_to_download = pieces_needed
        .iter()
        .map(|&piece| piece_len(&meta, piece))
        .sum();
    let bytes_to_write = changed.iter().map(|change| change.size).sum();
    let expected: HashSet<PathBuf> = meta.files.iter().map(|f| PathBuf::from(&f.path)).collect();
    let delete_list = if options.delete_orphans {
        diff::build_delete_list(target, &expected)?
    } else {
        diff::DeleteList::default()
    };
    let (delete_list, kept_files) =
        diff::partition_delete_list(&delete_list, &options.deletion.keep_files);

    let mut ops: Vec<SpaceOp> = changed
        .iter()
        .map(|change| SpaceOp::Write {
            old_size: change.old_size,
            new_size: change.size,
        })
        .collect();
    for &old_size in &delete_list.sizes {
        ops.push(SpaceOp::Delete { old_size });
    }
    let mut work_disk_bytes = 0u64;
    if let Some(work_dir) = work_dir
        && disk::same_filesystem(work_dir, target)
    {
        work_disk_bytes = bytes_to_download;
    }
    let mut disk_accounting = disk::account_space(&ops, work_disk_bytes);
    let mut history_enabled = false;
    let mut history_bytes = 0u64;
    if options.history.enabled {
        let changed_paths = history_changed_paths(&changed, options.use_manifest);
        let preview =
            history::preview_selective(target, &changed_paths, &delete_list.files)?;
        history_enabled = true;
        history_bytes = preview.bytes;
        if disk::same_filesystem(&options.history.effective_root(), target) {
            disk_accounting = disk::add_persistent_bytes(disk_accounting, preview.bytes);
        }
    }
    let required_disk_bytes =
        disk::required_free_bytes(disk_accounting, options.disk.low_space_mode);
    let mut free_disk_bytes = None;
    let mut disk_total_bytes = None;
    if let Some(space) = disk::disk_space_for_path(target) {
        free_disk_bytes = Some(space.available);
        disk_total_bytes = Some(space.total);
    }
    if let Some(avail) = options.disk.available_space_override {
        free_disk_bytes = Some(avail);
    }

    let plan = SharePlan {
        meta,
        changed,
        unchanged_count,
        delete_list,
        kept_files,
        pieces_needed,
        pieces_reused: local_match.iter().filter(|&&matched| matched).count(),
        bytes_to_download,
        bytes_to_write,
        required_disk_bytes,
        disk_accounting,
        work_disk_bytes,
        history_enabled,
        history_bytes,
        free_disk_bytes,
        disk_total_bytes,
    };
    progress.emit(&ShareEvent::Plan(plan.clone()));
    if !plan.delete_list.files.is_empty() {
        progress.emit(&ShareEvent::DeletionWarning {
            files: plan.delete_list.files.clone(),
        });
    }
    Ok(PlanWithLocalMatches { plan, local_match })
}

/// Fetch share metadata from `code`'s peer, verify its identity, and compute
/// the receiver plan without touching the target directory or downloading
/// content pieces.
pub fn plan_share_update(
    code: &ShareCode,
    config: TorrentConfig,
    target: &Path,
    options: &ShareOptions,
    progress: &ShareProgress,
) -> Result<SharePlan, ShareError> {
    let work_dir = config.save_dir.clone();
    let session = open_share_session(code, &config)?;
    emit_metadata(progress, &session.meta);
    let planned = plan_with_local_matches(
        session.meta.clone(),
        target,
        options,
        progress,
        Some(&work_dir),
    )?;
    Ok(planned.plan)
}

struct PieceSource<'a> {
    fetcher: &'a mut PieceFetcher,
    meta: &'a TorrentMeta,
    verified: HashSet<usize>,
    local_cache: Option<(usize, Vec<u8>)>,
}

fn verify_downloaded_piece(
    meta: &TorrentMeta,
    piece: usize,
    data: &[u8],
) -> Result<(), ShareError> {
    let actual_hash = lt::sha1_hex(data)?;
    let expected_len = piece_len(meta, piece);
    if data.len() as u64 != expected_len
        || !actual_hash.eq_ignore_ascii_case(&meta.piece_hashes[piece])
    {
        return Err(ShareError::CorruptPiece {
            piece,
            expected_len,
            actual_len: data.len(),
            expected_hash: meta.piece_hashes[piece].clone(),
            actual_hash,
        });
    }
    Ok(())
}

impl PieceSource<'_> {
    fn piece_bytes(&mut self, piece: usize) -> Result<&[u8], ShareError> {
        if !self.verified.contains(&piece) {
            let data = self.fetcher.read_piece(piece)?;
            verify_downloaded_piece(self.meta, piece, data)?;
            self.verified.insert(piece);
        }
        Ok(self.fetcher.read_piece(piece)?)
    }

    /// Re-read and hash a locally reused piece before trusting its bytes, so
    /// a file changed during a long download cannot be written unreviewed.
    fn local_piece_bytes(&mut self, piece: usize, target: &Path) -> Result<&[u8], ShareError> {
        let cached = matches!(self.local_cache, Some((cached, _)) if cached == piece);
        if !cached {
            let expected_len = piece_len(self.meta, piece);
            let mut buf = vec![0u8; expected_len as usize];
            let complete = read_local_piece_if_complete(self.meta, target, piece, &mut buf)?;
            let actual_hash = lt::sha1_hex(&buf)?;
            if !complete || !actual_hash.eq_ignore_ascii_case(&self.meta.piece_hashes[piece]) {
                return Err(ShareError::LocalPieceChanged { piece });
            }
            self.local_cache = Some((piece, buf));
        }
        Ok(&self
            .local_cache
            .as_ref()
            .expect("local piece cache populated")
            .1)
    }
}

/// Visit the desired bytes of `[start, start + len)` in order, reusing
/// verified local pieces and reading downloaded pieces from `source`.
fn visit_desired(
    source: &mut PieceSource<'_>,
    meta: &TorrentMeta,
    target: &Path,
    local_match: &[bool],
    start: u64,
    len: u64,
    mut visit: impl FnMut(&[u8]) -> Result<(), ShareError>,
) -> Result<(), ShareError> {
    let end = start
        .checked_add(len)
        .ok_or_else(|| ShareError::InvalidMetadata("file range overflows".into()))?;
    let mut pos = start;
    while pos < end {
        let piece = (pos / meta.piece_length) as usize;
        let piece_start = piece as u64 * meta.piece_length;
        let piece_end = (piece_start + meta.piece_length).min(meta.total_size);
        let seg_end = end.min(piece_end);
        let seg_len = (seg_end - pos) as usize;
        let in_piece = (pos - piece_start) as usize;
        if local_match[piece] {
            let data = source.local_piece_bytes(piece, target)?;
            visit(&data[in_piece..in_piece + seg_len])?;
        } else {
            let data = source.piece_bytes(piece)?;
            visit(&data[in_piece..in_piece + seg_len])?;
        }
        pos = seg_end;
    }
    Ok(())
}

fn desired_matches_local(
    source: &mut PieceSource<'_>,
    meta: &TorrentMeta,
    target: &Path,
    local_match: &[bool],
    file: &FileMeta,
) -> Result<bool, ShareError> {
    let path = target.join(&file.path);
    let Some(metadata) = local_regular_metadata(&path)? else {
        return Ok(false);
    };
    if metadata.len() != file.size {
        return Ok(false);
    }
    let mut local = File::open(&path)?;
    let mut same = true;
    let mut read_error: Option<std::io::Error> = None;
    visit_desired(
        source,
        meta,
        target,
        local_match,
        file.offset,
        file.size,
        |chunk| {
            if !same || read_error.is_some() {
                return Ok(());
            }
            let mut buf = vec![0u8; chunk.len()];
            match local.read_exact(&mut buf) {
                Ok(()) => {
                    if buf != chunk {
                        same = false;
                    }
                }
                Err(err) => read_error = Some(err),
            }
            Ok(())
        },
    )?;
    if let Some(err) = read_error {
        return Err(ShareError::Io(err));
    }
    Ok(same)
}

/// Ensure the target root exists and is a directory before any writes.
fn ensure_target_root(target: &Path) -> Result<(), ShareError> {
    match std::fs::metadata(target) {
        Ok(meta) if meta.is_dir() => Ok(()),
        Ok(_) => Err(ShareError::UnsafePath(target.to_path_buf())),
        Err(err) if err.kind() == ErrorKind::NotFound => {
            std::fs::create_dir_all(target)?;
            Ok(())
        }
        Err(err) => Err(ShareError::Io(err)),
    }
}

/// Validate/create the parent directories of a validated relative torrent
/// path without following symlinks inside `root`. Returns the final parent
/// directory to which the last path component should be joined.
fn ensure_safe_parent(root: &Path, rel: &Path, create: bool) -> Result<PathBuf, ShareError> {
    let components: Vec<Component<'_>> = rel.components().collect();
    if components.is_empty()
        || components
            .iter()
            .any(|c| !matches!(c, Component::Normal(_)))
    {
        return Err(ShareError::UnsafePath(rel.to_path_buf()));
    }
    let mut cur = root.to_path_buf();
    for comp in components.iter().take(components.len() - 1) {
        let Component::Normal(name) = comp else {
            unreachable!("validated normal components");
        };
        cur.push(name);
        match std::fs::symlink_metadata(&cur) {
            Ok(meta) if meta.file_type().is_symlink() => {
                return Err(ShareError::UnsafePath(rel.to_path_buf()));
            }
            Ok(meta) if meta.is_dir() => {}
            Ok(_) => {
                if create {
                    return Err(ShareError::UnsafePath(rel.to_path_buf()));
                }
                // A non-directory parent has no children; deletion will find
                // the target absent and skip it.
                return Ok(root.join(rel.parent().unwrap_or_else(|| Path::new(""))));
            }
            Err(err) if matches!(err.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => {
                if !create {
                    return Ok(root.join(rel.parent().unwrap_or_else(|| Path::new(""))));
                }
                match std::fs::create_dir(&cur) {
                    Ok(()) => {}
                    Err(err) if err.kind() == ErrorKind::AlreadyExists => {
                        let meta = std::fs::symlink_metadata(&cur)?;
                        if meta.file_type().is_symlink() || !meta.is_dir() {
                            return Err(ShareError::UnsafePath(rel.to_path_buf()));
                        }
                    }
                    Err(err) => return Err(ShareError::Io(err)),
                }
            }
            Err(err) => return Err(ShareError::Io(err)),
        }
    }
    Ok(cur)
}

/// Clear anything at an expected file path that would block the atomic rename:
/// an empty directory is removed; non-atomic low-space mode also removes an
/// existing file/symlink before staging the replacement.
fn prepare_file_target(
    target_path: &Path,
    display_path: &Path,
    low_space: bool,
) -> Result<(), ShareError> {
    let fail = |message: String| ShareError::FileFailed {
        path: display_path.to_path_buf(),
        message,
    };
    match std::fs::symlink_metadata(target_path) {
        Ok(meta) if meta.is_dir() && !meta.file_type().is_symlink() => {
            std::fs::remove_dir(target_path).map_err(|err| fail(err.to_string()))?;
            Ok(())
        }
        Ok(meta) if low_space && (meta.is_file() || meta.file_type().is_symlink()) => {
            std::fs::remove_file(target_path).map_err(|err| fail(err.to_string()))?;
            Ok(())
        }
        Ok(_) => Ok(()),
        Err(err) if matches!(err.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => Ok(()),
        Err(err) => Err(fail(err.to_string())),
    }
}

fn write_share_file_atomic(
    source: &mut PieceSource<'_>,
    meta: &TorrentMeta,
    target: &Path,
    local_match: &[bool],
    file: &FileMeta,
    low_space: bool,
) -> Result<u64, ShareError> {
    let rel = Path::new(&file.path);
    let parent = ensure_safe_parent(target, rel, true)?;
    let file_name = rel
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .ok_or_else(|| ShareError::InvalidMetadata(format!("file '{}' has no name", file.path)))?;
    let target_path = parent.join(&file_name);
    let display_path = PathBuf::from(&file.path);
    prepare_file_target(&target_path, &display_path, low_space)?;
    let (tmp, mut out) =
        crate::updater::create_sibling_temp(&parent, &file_name).map_err(|err| {
            ShareError::FileFailed {
                path: display_path.clone(),
                message: err.to_string(),
            }
        })?;

    let result = (|| -> Result<(), ShareError> {
        visit_desired(
            source,
            meta,
            target,
            local_match,
            file.offset,
            file.size,
            |chunk| {
                out.write_all(chunk)?;
                Ok(())
            },
        )?;
        out.flush()?;
        out.sync_all()?;
        Ok(())
    })();

    match result {
        Ok(()) => {
            if let Err(err) = std::fs::rename(&tmp, &target_path) {
                let _ = std::fs::remove_file(&tmp);
                return Err(ShareError::FileFailed {
                    path: display_path,
                    message: format!("rename failed: {err}"),
                });
            }
            Ok(file.size)
        }
        Err(err) => {
            let _ = std::fs::remove_file(&tmp);
            Err(match err {
                ShareError::Io(io_err) => ShareError::FileFailed {
                    path: display_path,
                    message: io_err.to_string(),
                },
                other => other,
            })
        }
    }
}

fn delete_share_orphans(
    target: &Path,
    files: &[PathBuf],
    progress: &ShareProgress,
) -> Result<usize, ShareError> {
    let mut deleted = 0usize;
    for rel in files {
        if !diff::is_safe_relative_path(rel) {
            return Err(ShareError::UnsafeDeletePath(rel.clone()));
        }
        ensure_safe_parent(target, rel, false)?;
        let path = target.join(rel);
        match std::fs::symlink_metadata(&path) {
            Ok(metadata) if metadata.is_file() || metadata.file_type().is_symlink() => {
                std::fs::remove_file(&path)?;
                deleted += 1;
                progress.emit(&ShareEvent::FileDeleted { path: rel.clone() });
                crate::updater::prune_empty_dirs(target, path.parent());
            }
            _ => {}
        }
    }
    Ok(deleted)
}

/// Remove confirmed orphans that conflict with changed paths (an orphan file
/// blocking a new directory, or orphan directory contents blocking a new
/// file) before writing starts. Other orphans are deleted after all writes.
fn delete_conflicting_orphans(
    target: &Path,
    changed: &[ShareFileChange],
    files: &[PathBuf],
    progress: &ShareProgress,
) -> Result<usize, ShareError> {
    let conflicts: Vec<PathBuf> = files
        .iter()
        .filter(|orphan| {
            changed
                .iter()
                .any(|change| change.path.starts_with(orphan) || orphan.starts_with(&change.path))
        })
        .cloned()
        .collect();
    delete_share_orphans(target, &conflicts, progress)
}

/// Receive a shared folder into `target`: fetch and verify metadata, compute
/// local piece hashes over the shared layout, download only differing pieces,
/// write only changed files atomically, and apply the C4 deletion policy.
pub fn receive_share_update(
    code: &ShareCode,
    config: TorrentConfig,
    target: &Path,
    options: &ShareOptions,
    progress: &ShareProgress,
) -> Result<ShareUpdateReport, ShareError> {
    let work_dir = config.save_dir.clone();
    let mut session = open_share_session(code, &config)?;
    emit_metadata(progress, &session.meta);
    let meta = session.meta.clone();
    let planned = plan_with_local_matches(meta, target, options, progress, Some(&work_dir))?;
    let plan = planned.plan;
    let local_match = planned.local_match;
    diff::enforce_deletion_confirmation(&plan.delete_list.files, options.deletion.confirm_delete)?;
    disk::enforce_budget(plan.free_disk_bytes, plan.disk_accounting, &options.disk)?;

    let needed = plan.pieces_needed.clone();
    session.fetcher.download_pieces(&needed)?;

    if options.history.enabled {
        let changed_paths = history_changed_paths(&plan.changed, options.use_manifest);
        history::capture_selective(
            &options.history,
            target,
            &changed_paths,
            &plan.delete_list.files,
        )?;
    }

    ensure_target_root(target)?;
    let low_space = options.disk.low_space_mode;
    let mut files_deleted = if low_space {
        // Non-atomic low-space path: delete orphans before writing and remove
        // each replaced file before its replacement is staged.
        delete_share_orphans(target, &plan.delete_list.files, progress)?
    } else {
        delete_conflicting_orphans(target, &plan.changed, &plan.delete_list.files, progress)?
    };
    let mut files_written = 0usize;
    let mut files_skipped = 0usize;
    let mut bytes_written = 0u64;
    {
        let mut source = PieceSource {
            fetcher: &mut session.fetcher,
            meta: &plan.meta,
            verified: HashSet::new(),
            local_cache: None,
        };
        let total = plan.changed.len();
        for (index, change) in plan.changed.iter().enumerate() {
            let file = &plan.meta.files[change.file_index];
            if desired_matches_local(&mut source, &plan.meta, target, &local_match, file)? {
                files_skipped += 1;
                continue;
            }
            progress.emit(&ShareEvent::FileStarted {
                index,
                total,
                path: change.path.clone(),
                size: file.size,
            });
            let written = write_share_file_atomic(
                &mut source,
                &plan.meta,
                target,
                &local_match,
                file,
                low_space,
            )?;
            files_written += 1;
            bytes_written += written;
            progress.emit(&ShareEvent::FileFinished {
                index,
                total,
                path: change.path.clone(),
                size: written,
            });
        }
    }

    if !low_space {
        files_deleted += delete_share_orphans(target, &plan.delete_list.files, progress)?;
    }
    for path in &plan.kept_files {
        progress.emit(&ShareEvent::FileKept { path: path.clone() });
    }
    if options.use_manifest {
        let mut install_manifest = InstallManifest::default();
        for file in &plan.meta.files {
            let rel = PathBuf::from(&file.path);
            let (crc32, size) = diff::file_crc32(&target.join(&rel))?;
            install_manifest.entries.insert(
                rel.clone(),
                ManifestEntry {
                    path: rel,
                    size,
                    crc32,
                },
            );
        }
        install_manifest.save(target)?;
    }

    let status = session.fetcher.status();
    let report = ShareUpdateReport {
        files_written,
        files_skipped,
        files_deleted,
        files_kept: plan.kept_files.clone(),
        bytes_written,
        pieces_downloaded: session.fetcher.pieces_requested(),
        piece_bytes_downloaded: session.fetcher.requested_bytes(),
        payload_download: status.total_payload_download,
        plan,
    };
    progress.emit(&ShareEvent::Complete(report.clone()));
    Ok(report)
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

#[cfg(test)]
mod validation_tests {
    use super::{FileMeta, ShareError, TorrentMeta, validate_meta};

    fn valid_meta() -> TorrentMeta {
        TorrentMeta {
            name: "pack".into(),
            info_hash: "a".repeat(40),
            sha256: "b".repeat(64),
            piece_length: 16,
            num_pieces: 1,
            total_size: 4,
            files: vec![FileMeta {
                path: "a.bin".into(),
                offset: 0,
                size: 4,
            }],
            piece_hashes: vec!["c".repeat(40)],
        }
    }

    fn assert_invalid(meta: &TorrentMeta) {
        assert!(
            matches!(validate_meta(meta), Err(ShareError::InvalidMetadata(_))),
            "expected InvalidMetadata, got {:?}",
            validate_meta(meta)
        );
    }

    #[test]
    fn validate_meta_rejects_inconsistent_layouts() {
        assert!(validate_meta(&valid_meta()).is_ok());

        let mut meta = valid_meta();
        meta.piece_length = 0;
        assert_invalid(&meta);

        let mut meta = valid_meta();
        meta.piece_hashes.clear();
        assert_invalid(&meta);

        let mut meta = valid_meta();
        meta.piece_hashes[0] = "not-a-sha1".into();
        assert_invalid(&meta);

        let mut meta = valid_meta();
        meta.num_pieces = 2;
        meta.piece_hashes.push("d".repeat(40));
        assert_invalid(&meta);

        let mut meta = valid_meta();
        meta.files[0].offset = 1;
        assert_invalid(&meta);

        let mut meta = valid_meta();
        meta.files[0].path = "../escape.bin".into();
        assert_invalid(&meta);

        let mut meta = valid_meta();
        meta.files.push(FileMeta {
            path: "a.bin".into(),
            offset: 4,
            size: 0,
        });
        assert_invalid(&meta);

        let mut meta = valid_meta();
        meta.total_size = 5;
        assert_invalid(&meta);

        let mut meta = valid_meta();
        meta.files[0].size = u64::MAX;
        assert_invalid(&meta);
    }
}
