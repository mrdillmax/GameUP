//! Optional rollback history (SPEC C16).
//!
//! Off by default. When enabled for an update, GameUP saves the files that
//! will be replaced or deleted (or the whole previous target tree for a clean
//! reinstall) under `<cache>/gameup/history/<target-key>/`. A rollback restores
//! that previous version; history usage can be inspected and cleaned up.

use crate::diff;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::fs::{self, File, OpenOptions};
use std::io::{self, ErrorKind, Write};
use std::path::{Component, Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

pub const HISTORY_VERSION: u32 = 1;
const KEY_LEN: usize = 40;

#[derive(Debug, thiserror::Error)]
pub enum HistoryError {
    #[error("history I/O error: {0}")]
    Io(#[from] io::Error),
    #[error("history JSON error: {0}")]
    Json(#[from] serde_json::Error),
    #[error("invalid history state: {0}")]
    InvalidState(String),
    #[error("history contains an unsafe path: '{0}'")]
    UnsafePath(PathBuf),
    #[error("history entry belongs to target '{expected}', not '{actual}'")]
    TargetMismatch { expected: PathBuf, actual: PathBuf },
    #[error("no rollback history for target '{}'", .0.display())]
    Missing(PathBuf),
}

/// Which update pipeline created the history entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum HistoryMode {
    Selective,
    Reinstall,
}

impl HistoryMode {
    pub fn label(self) -> &'static str {
        match self {
            HistoryMode::Selective => "Selective",
            HistoryMode::Reinstall => "Reinstall",
        }
    }
}

/// Opt-in history controls carried by the update option structs.
#[derive(Debug, Clone, Default)]
pub struct HistoryOptions {
    pub enabled: bool,
    /// Override storage root (tests/tools); default is [`default_root`].
    pub root: Option<PathBuf>,
}

impl HistoryOptions {
    pub fn effective_root(&self) -> PathBuf {
        self.root.clone().unwrap_or_else(default_root)
    }
}

/// What enabling history would store for an update, computed before any
/// target file is modified so callers can show its disk cost.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CapturePreview {
    /// Existing regular files that will be backed up (relative paths).
    pub files: Vec<PathBuf>,
    /// Relative paths that do not exist yet and will be removed on rollback.
    pub added: Vec<PathBuf>,
    /// Relative directories present before a reinstall.
    pub dirs: Vec<PathBuf>,
    /// Total logical bytes of [`Self::files`].
    pub bytes: u64,
    /// Whether the target directory existed before a reinstall.
    pub target_existed: bool,
}

fn default_target_existed() -> bool {
    true
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HistoryState {
    pub version: u32,
    pub target: PathBuf,
    pub mode: HistoryMode,
    /// Relative paths whose previous bytes are stored in the entry.
    pub files: Vec<PathBuf>,
    /// Relative paths that did not exist before the update (removed on rollback).
    pub added: Vec<PathBuf>,
    /// Relative directories restored for a reinstall (files imply parents).
    #[serde(default)]
    pub dirs: Vec<PathBuf>,
    /// False when a reinstall started from a missing target.
    #[serde(default = "default_target_existed")]
    pub target_existed: bool,
    pub created_unix_secs: u64,
}

impl HistoryState {
    fn empty(target: PathBuf, mode: HistoryMode) -> Self {
        Self {
            version: HISTORY_VERSION,
            target,
            mode,
            files: Vec::new(),
            added: Vec::new(),
            dirs: Vec::new(),
            target_existed: true,
            created_unix_secs: now_unix_secs(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HistoryInfo {
    pub state: HistoryState,
    /// Logical bytes of the backed-up files.
    pub stored_bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RollbackReport {
    pub restored_files: usize,
    pub removed_added: usize,
    pub bytes_restored: u64,
    pub history_bytes_freed: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct HistoryCleanup {
    pub removed_entries: usize,
    pub bytes_freed: u64,
}

/// Default history storage root: `<cache>/gameup/history`.
pub fn default_root() -> PathBuf {
    crate::lifecycle::cache_dir().join("history")
}

mod capture;
mod cleanup;
mod rollback;
mod store;

pub use self::capture::{
    capture_reinstall, capture_selective, preview_reinstall, preview_selective,
};
pub use self::cleanup::{cleanup, list, lookup};
pub use self::rollback::rollback;
pub use self::store::entry_dir;
use self::store::now_unix_secs;

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "gameup-history-unit-{}-{tag}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn selective_capture_and_rollback_handle_nested_paths() {
        let dir = temp_dir("nested");
        let target = dir.join("target");
        fs::create_dir_all(target.join("a/b")).unwrap();
        fs::write(target.join("a/b/old.txt"), b"old").unwrap();
        fs::write(target.join("keep.txt"), b"keep").unwrap();
        let root = dir.join("history");
        let options = HistoryOptions {
            enabled: true,
            root: Some(root.clone()),
        };
        capture_selective(
            &options,
            &target,
            &[PathBuf::from("a/b/old.txt"), PathBuf::from("a/new.txt")],
            &[],
        )
        .unwrap();
        // Simulate the update.
        fs::write(target.join("a/b/old.txt"), b"bad").unwrap();
        fs::write(target.join("a/new.txt"), b"new").unwrap();

        let info = lookup(&root, &target).unwrap().unwrap();
        assert_eq!(info.stored_bytes, 3);
        assert_eq!(info.state.added, vec![PathBuf::from("a/new.txt")]);
        let report = rollback(&root, &target).unwrap();
        assert_eq!(report.restored_files, 1);
        assert_eq!(report.removed_added, 1);
        assert_eq!(fs::read(target.join("a/b/old.txt")).unwrap(), b"old");
        assert!(!target.join("a/new.txt").exists());
        assert!(lookup(&root, &target).unwrap().is_none());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn disabled_capture_writes_nothing() {
        let dir = temp_dir("disabled");
        let target = dir.join("target");
        fs::create_dir_all(&target).unwrap();
        fs::write(target.join("old.txt"), b"old").unwrap();
        let root = dir.join("history");
        let options = HistoryOptions {
            enabled: false,
            root: Some(root.clone()),
        };
        capture_selective(
            &options,
            &target,
            &[PathBuf::from("old.txt")],
            &[],
        )
        .unwrap();
        capture_reinstall(&options, &target).unwrap();
        assert!(!root.exists());

        let _ = fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn rollback_preserves_executable_permissions() {
        use std::os::unix::fs::PermissionsExt;

        let dir = temp_dir("permissions");
        let target = dir.join("target");
        fs::create_dir_all(&target).unwrap();
        let script = target.join("run.sh");
        fs::write(&script, b"#!/bin/sh\necho old\n").unwrap();
        fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
        let root = dir.join("history");
        let options = HistoryOptions {
            enabled: true,
            root: Some(root.clone()),
        };
        capture_selective(&options, &target, &[PathBuf::from("run.sh")], &[]).unwrap();
        fs::write(&script, b"new").unwrap();
        fs::set_permissions(&script, fs::Permissions::from_mode(0o644)).unwrap();

        rollback(&root, &target).unwrap();
        let mode = fs::metadata(&script).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o755);
        assert_eq!(fs::read(&script).unwrap(), b"#!/bin/sh\necho old\n");

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn cleanup_ignores_unrelated_lookalike_entries() {
        let dir = temp_dir("cleanup-ignore");
        let root = dir.join("history");
        fs::create_dir_all(root.join("0123456789abcdef0123456789abcdef01234567")).unwrap();
        fs::write(
            root.join("0123456789abcdef0123456789abcdef01234567/keep.txt"),
            b"not history",
        )
        .unwrap();
        let report = cleanup(&root, None).unwrap();
        assert_eq!(report.removed_entries, 0);
        assert!(root
            .join("0123456789abcdef0123456789abcdef01234567/keep.txt")
            .exists());

        let _ = fs::remove_dir_all(&dir);
    }
}
