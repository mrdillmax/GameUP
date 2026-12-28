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


mod code;
mod metadata;
mod planning;
mod receiver;
mod sender;

pub use metadata::{fetch_metadata, fetch_share_metadata};
pub use planning::plan_share_update;
pub use receiver::receive_share_update;
pub use sender::{build_folder_torrent, build_share, list_folder_entries, resolve_peer_ip};

#[cfg(test)]
use metadata::validate_meta;
#[cfg(test)]
use sender::{is_safe_share_path, normalize_relative};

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
