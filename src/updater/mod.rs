//! Step 4: Selective update orchestration.
//!
//! Pipeline: parse only the ZIP tail / central directory (fetching just the
//! pieces that hold them, when the source is a torrent), diff against the local
//! game folder, then download/extract only the changed entries. Every file is
//! streamed through a temporary file, CRC32-verified, and atomically renamed
//! into place. Orphaned files are deleted only after all writes succeeded.

use crate::diff::{
    self, ChangeReason, DeletionNotConfirmed, DeletionOptions, DiffManifest, DiffOptions,
};
use crate::disk::{self, DiskAccounting, DiskBudgetError, DiskBudgetOptions, SpaceOp};
use crate::filter::FilterOptions;
use crate::history::{self, HistoryOptions};
use crate::manifest::ManifestError;
use crate::reinstall::{self, ArchiveFormat, ReinstallOptions, ReinstallReport};
use crate::torrent::{TorrentConfig, TorrentError, TorrentReader, TorrentSourceSpec};
use crate::ziparch::{self, ZipArchive, ZipEntry, ZipError};
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

#[derive(Debug, thiserror::Error)]
pub enum UpdateError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("ZIP error: {0}")]
    Zip(#[from] ZipError),
    #[error("diff error: {0}")]
    Diff(#[from] diff::DiffError),
    #[error("torrent error: {0}")]
    Torrent(#[from] TorrentError),
    #[error("failed to update '{path}': {message}")]
    FileFailed { path: PathBuf, message: String },
    #[error("unsupported archive: {0}")]
    UnsupportedArchive(String),
    #[error("update interrupted")]
    Interrupted,
    #[error("resume error: {0}")]
    Resume(#[from] crate::resume::ResumeError),
    #[error("reinstall error: {0}")]
    Reinstall(#[from] crate::reinstall::ReinstallError),
    #[error(transparent)]
    DiskBudget(#[from] DiskBudgetError),
    #[error(transparent)]
    DeletionNotConfirmed(#[from] DeletionNotConfirmed),
    #[error(transparent)]
    Manifest(#[from] ManifestError),
    #[error(transparent)]
    History(#[from] history::HistoryError),
    #[error("unsafe path in deletion list: '{0}'")]
    UnsafeDeletePath(PathBuf),
}

/// One planned change, suitable for displaying to a user (CLI/TUI/GUI).
#[derive(Debug, Clone)]
pub struct PlannedChange {
    /// Path relative to the game root.
    pub path: PathBuf,
    /// Path inside the archive.
    pub archive_name: String,
    pub reason: ChangeReason,
    pub compressed_size: u64,
    pub uncompressed_size: u64,
    pub old_size: u64,
    pub crc32: u32,
}

#[derive(Debug, Clone)]
pub struct PlanSummary {
    pub archive_size: u64,
    pub total_archive_entries: usize,
    pub changed: Vec<PlannedChange>,
    pub unchanged_count: usize,
    pub skipped_count: usize,
    pub delete_files: Vec<PathBuf>,
    /// Local files absent from the archive that the user chose to keep.
    pub kept_files: Vec<PathBuf>,
    /// Automatically detected single archive root; `None` for explicit prefixes,
    /// root-level layouts, and multi-root archives.
    pub detected_prefix: Option<String>,
    /// Sum of compressed sizes of changed entries (bytes to decompress/extract).
    pub changed_compressed_bytes: u64,
    /// Sum of uncompressed sizes of changed entries.
    pub changed_uncompressed_bytes: u64,
    /// Disk space needed on the game filesystem to perform this plan.
    pub required_disk_bytes: u64,
    /// Net permanent and temporary peak disk usage for this plan.
    pub disk_accounting: DiskAccounting,
    /// Work/cache bytes on the target filesystem during the update.
    pub work_disk_bytes: u64,
    /// Whether optional rollback history is enabled for this plan.
    pub history_enabled: bool,
    /// Bytes enabling rollback history would store (exposed before use).
    pub history_bytes: u64,
    /// Free bytes on the filesystem containing the game directory.
    pub free_disk_bytes: Option<u64>,
    /// Total size of the filesystem containing the game directory.
    pub disk_total_bytes: Option<u64>,
    /// Effective opt-in include/exclude filters (empty when disabled).
    pub filters: FilterOptions,
    /// SHA-256 fingerprint of the local archive file, when computed.
    pub archive_sha256: Option<String>,
}

impl PlanSummary {
    pub fn new_files(&self) -> usize {
        self.changed
            .iter()
            .filter(|c| c.reason == ChangeReason::Missing)
            .count()
    }

    pub fn modified_files(&self) -> usize {
        self.changed.len() - self.new_files()
    }
}

#[derive(Debug, Clone, Default)]
pub struct TorrentTransfer {
    pub archive_size: u64,
    pub piece_length: u64,
    pub pieces_total: usize,
    pub pieces_requested: usize,
    pub requested_piece_bytes: u64,
    pub payload_downloaded: i64,
    pub payload_uploaded: i64,
}

#[derive(Debug, Clone)]
pub struct UpdateReport {
    pub plan: PlanSummary,
    pub files_written: usize,
    pub files_deleted: usize,
    pub files_kept: Vec<PathBuf>,
    pub bytes_written: u64,
    pub torrent: Option<TorrentTransfer>,
}

#[derive(Debug, Clone)]
pub enum UpdateEvent {
    ParsingArchive,
    TorrentMetadata {
        archive_size: u64,
        piece_length: u64,
        pieces_total: usize,
    },
    Plan(PlanSummary),
    /// Emitted before modifying the target directory when local files are
    /// absent from the new archive and scheduled for deletion.
    DeletionWarning {
        files: Vec<PathBuf>,
    },
    FileStarted {
        index: usize,
        total: usize,
        path: PathBuf,
        compressed_size: u64,
        uncompressed_size: u64,
    },
    FileFinished {
        index: usize,
        total: usize,
        path: PathBuf,
        uncompressed_size: u64,
    },
    FileDeleted {
        path: PathBuf,
    },
    FileKept {
        path: PathBuf,
    },
    /// A non-ZIP torrent is being fully downloaded because selective extraction
    /// is impossible (7z/RAR).
    ReinstallDownload {
        archive_size: u64,
        format: String,
    },
    /// A full reinstall was planned (old folder removed, archive unpacked fresh).
    ReinstallPlanned {
        plan: PlanSummary,
        format: String,
        reason: String,
    },
    ExtractStarted {
        total_entries: usize,
        total_bytes: u64,
    },
    ReinstallComplete {
        extracted_entries: usize,
        total_bytes: u64,
    },
    Complete(UpdateReport),
}

/// Thread-safe progress callback: events can be forwarded to a CLI printer, a
/// TUI/GUI channel, a test collector, etc. `core` stays UI-agnostic.
type ProgressCallback = dyn FnMut(&UpdateEvent) + Send;

#[derive(Clone)]
pub struct Progress(Arc<Mutex<ProgressCallback>>);

impl Progress {
    pub fn new<F: FnMut(&UpdateEvent) + Send + 'static>(f: F) -> Self {
        Self(Arc::new(Mutex::new(f)))
    }

    pub fn silent() -> Self {
        Self::new(|_| {})
    }

    pub fn emit(&self, event: &UpdateEvent) {
        if let Ok(mut guard) = self.0.lock() {
            (guard)(event);
        }
    }
}

#[derive(Debug, Clone)]
pub struct SelectiveOptions {
    /// Only consider archive entries under this prefix (e.g. `"Game/"`) and
    /// strip it when mapping to local paths.
    pub include_prefix: Option<String>,
    /// Detect and delete local files that are not present in the archive
    /// (enabled by default).
    pub delete_orphans: bool,
    /// Deletion confirmation and keep-selection options.
    pub deletion: DeletionOptions,
    /// Optional opt-in manifest mode: record GameUP-installed files in
    /// `.gameup-manifest` (off by default).
    pub use_manifest: bool,
    /// Optional opt-in rollback history: keep replaced/deleted files for
    /// `gameup rollback` (off by default).
    pub history: HistoryOptions,
    /// Disk-space budget and low-space mode options.
    pub disk: DiskBudgetOptions,
    /// Optional opt-in include/exclude filters (off by default).
    pub filters: FilterOptions,
}

impl Default for SelectiveOptions {
    fn default() -> Self {
        Self {
            include_prefix: None,
            delete_orphans: true,
            deletion: DeletionOptions::default(),
            use_manifest: false,
            history: HistoryOptions::default(),
            disk: DiskBudgetOptions::default(),
            filters: FilterOptions::default(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct PlanResult {
    pub plan: PlanSummary,
    pub torrent: Option<TorrentTransfer>,
}

mod atomic;
mod auto;
mod plan;
mod update;

#[cfg(test)]
use self::plan::{delete_orphans, prepare};
pub use self::atomic::write_entry_atomic;
pub(crate) use self::atomic::{create_sibling_temp, prune_empty_dirs};
pub(crate) use self::plan::plan_from_manifest;
pub use self::auto::{UpdateOutcome, update_from_torrent_auto};
pub use self::update::{
    plan_from_local_archive, plan_from_open_torrent, plan_from_torrent,
    selective_update_from_archive, selective_update_from_reader,
    selective_update_from_torrent,
};

#[cfg(test)]
mod tests {
    use super::*;
    use crate::disk::DiskBudgetError;
    use std::io::Write;
    use zip::CompressionMethod;
    use zip::write::SimpleFileOptions;

    fn make_zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut buf = std::io::Cursor::new(Vec::new());
        {
            let mut w = zip::ZipWriter::new(&mut buf);
            let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
            for (name, data) in entries {
                w.start_file(*name, opts).unwrap();
                w.write_all(data).unwrap();
            }
            w.finish().unwrap();
        }
        buf.into_inner()
    }

    fn temp_dir(label: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "gameup-updater-test-{}-{}",
            std::process::id(),
            label
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn plan_event_carries_exact_payload_for_missing_modified_and_unchanged_entries() {
        let dir = temp_dir("event-payload");
        fs::write(dir.join("modified.txt"), b"old").unwrap();

        let archive = make_zip(&[
            ("modified.txt", b"new-value"),
            ("new.txt", b"brand-new"),
            ("unchanged.txt", b"same"),
        ]);
        fs::write(dir.join("unchanged.txt"), b"same").unwrap();

        let events = Arc::new(Mutex::new(Vec::new()));
        let events_ref = Arc::clone(&events);
        let progress = Progress::new(move |event| {
            events_ref.lock().unwrap().push(event.clone());
        });
        let mut cursor = std::io::Cursor::new(&archive);

        let (_, _, plan) = prepare(
            &mut cursor,
            archive.len() as u64,
            &dir,
            &SelectiveOptions::default(),
            None,
            &progress,
        )
        .unwrap();

        let payloads: Vec<_> = events
            .lock()
            .unwrap()
            .iter()
            .filter_map(|event| match event {
                UpdateEvent::Plan(payload) => Some(payload.clone()),
                _ => None,
            })
            .collect();
        assert_eq!(payloads.len(), 1);
        assert_eq!(payloads[0].changed.len(), 2);
        assert_eq!(payloads[0].unchanged_count, 1);
        let modified = payloads[0]
            .changed
            .iter()
            .find(|change| change.path == *"modified.txt")
            .unwrap();
        assert_eq!(
            modified.reason,
            ChangeReason::SizeMismatch { local_size: 3 }
        );
        assert_eq!(modified.old_size, 3);
        assert_eq!(modified.uncompressed_size, 9);
        let new = payloads[0]
            .changed
            .iter()
            .find(|change| change.path == *"new.txt")
            .unwrap();
        assert_eq!(new.reason, ChangeReason::Missing);
        assert_eq!(new.old_size, 0);
        assert_eq!(new.uncompressed_size, 9);
        assert_eq!(
            payloads[0].changed_compressed_bytes,
            plan.changed_compressed_bytes
        );

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn replacement_plan_reports_small_net_change_and_largest_temp_peak() {
        let dir = temp_dir("replace-plan");
        let old_big = vec![b'A'; 10 * 1024];
        let new_big = vec![b'B'; 11 * 1024];
        let small = vec![b'C'; 1024];
        fs::write(dir.join("big.bin"), &old_big).unwrap();
        fs::write(dir.join("keep.bin"), b"unchanged").unwrap();

        let archive = make_zip(&[
            ("big.bin", &new_big),
            ("keep.bin", b"unchanged"),
            ("small.bin", &small),
        ]);
        let mut cursor = std::io::Cursor::new(&archive);
        let (_, _, plan) = prepare(
            &mut cursor,
            archive.len() as u64,
            &dir,
            &SelectiveOptions::default(),
            None,
            &Progress::silent(),
        )
        .unwrap();

        // Net change is +1 KiB (big.bin) + 1 KiB (small.bin) = +2 KiB.
        assert_eq!(plan.disk_accounting.net_change_bytes, 2048);
        // Temporary peak is 11 KiB (writing big.bin temp before old big.bin is replaced).
        assert_eq!(plan.disk_accounting.temporary_peak_bytes, 11 * 1024);
        assert_eq!(plan.required_disk_bytes, 11 * 1024);
        // Total changed uncompressed bytes is 12 KiB, distinct from net change.
        assert_eq!(plan.changed_uncompressed_bytes, 12 * 1024);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn default_mode_blocks_when_free_space_below_temporary_peak() {
        let dir = temp_dir("block-peak");
        let old_big = vec![b'A'; 10 * 1024];
        let new_big = vec![b'B'; 11 * 1024];
        fs::write(dir.join("big.bin"), &old_big).unwrap();

        let archive = make_zip(&[("big.bin", &new_big)]);
        let mut cursor = std::io::Cursor::new(&archive);
        let opts = SelectiveOptions {
            disk: DiskBudgetOptions {
                available_space_override: Some(4 * 1024),
                ..Default::default()
            },
            ..Default::default()
        };
        let err = selective_update_from_reader(
            &mut cursor,
            archive.len() as u64,
            &dir,
            &opts,
            &Progress::silent(),
        )
        .unwrap_err();
        assert!(matches!(
            err,
            UpdateError::DiskBudget(DiskBudgetError::Insufficient {
                needed,
                available: 4096
            }) if needed == 11 * 1024
        ));
        // Existing file must remain untouched.
        assert_eq!(fs::read(dir.join("big.bin")).unwrap(), old_big);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn low_space_mode_requires_risk_confirmation_and_updates_when_confirmed() {
        let dir = temp_dir("low-space");
        let old_big = vec![b'A'; 10 * 1024];
        let new_big = vec![b'B'; 11 * 1024];
        fs::write(dir.join("big.bin"), &old_big).unwrap();
        fs::write(dir.join("orphan.bin"), b"orphan-data").unwrap();

        let archive = make_zip(&[("big.bin", &new_big)]);
        let mut cursor = std::io::Cursor::new(&archive);

        // Unconfirmed low-space mode must fail before touching disk.
        let mut unconfirmed = SelectiveOptions {
            delete_orphans: true,
            disk: DiskBudgetOptions {
                low_space_mode: true,
                confirm_low_space_risk: false,
                available_space_override: Some(2 * 1024),
            },
            ..Default::default()
        };
        unconfirmed.deletion.confirm_delete = true;
        let err = selective_update_from_reader(
            &mut cursor,
            archive.len() as u64,
            &dir,
            &unconfirmed,
            &Progress::silent(),
        )
        .unwrap_err();
        assert!(matches!(
            err,
            UpdateError::DiskBudget(DiskBudgetError::LowSpaceRiskNotConfirmed)
        ));
        assert_eq!(fs::read(dir.join("big.bin")).unwrap(), old_big);
        assert!(dir.join("orphan.bin").exists());

        // Confirmed low-space mode needs only low_space_peak_bytes (1024 - 11 = 1013 bytes).
        cursor.set_position(0);
        let mut confirmed = SelectiveOptions {
            delete_orphans: true,
            disk: DiskBudgetOptions {
                low_space_mode: true,
                confirm_low_space_risk: true,
                available_space_override: Some(2 * 1024),
            },
            ..Default::default()
        };
        confirmed.deletion.confirm_delete = true;
        let report = selective_update_from_reader(
            &mut cursor,
            archive.len() as u64,
            &dir,
            &confirmed,
            &Progress::silent(),
        )
        .unwrap();
        assert_eq!(report.files_written, 1);
        assert_eq!(report.files_deleted, 1);
        assert_eq!(fs::read(dir.join("big.bin")).unwrap(), new_big);
        assert!(!dir.join("orphan.bin").exists());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn default_plan_detects_missing_local_files_and_emits_deletion_warning() {
        let dir = temp_dir("default-delete-warn");
        fs::write(dir.join("a.txt"), b"v1").unwrap();
        fs::write(dir.join("extra.txt"), b"extra").unwrap();
        fs::create_dir_all(dir.join("sub")).unwrap();
        fs::write(dir.join("sub/old.txt"), b"old").unwrap();

        let archive = make_zip(&[("a.txt", b"v2")]);
        let mut cursor = std::io::Cursor::new(&archive);
        let events = Arc::new(Mutex::new(Vec::new()));
        let events_ref = Arc::clone(&events);
        let progress = Progress::new(move |ev| {
            events_ref.lock().unwrap().push(ev.clone());
        });

        let (_, _, plan) = prepare(
            &mut cursor,
            archive.len() as u64,
            &dir,
            &SelectiveOptions::default(),
            None,
            &progress,
        )
        .unwrap();

        assert_eq!(
            plan.delete_files,
            vec![PathBuf::from("extra.txt"), PathBuf::from("sub/old.txt")]
        );
        let events = events.lock().unwrap();
        assert!(events.iter().any(|e| matches!(
            e,
            UpdateEvent::DeletionWarning { files }
                if files == &vec![PathBuf::from("extra.txt"), PathBuf::from("sub/old.txt")]
        )));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn update_requires_confirmation_when_deletions_present_and_preserves_kept_files() {
        let dir = temp_dir("keep-and-confirm");
        fs::write(dir.join("a.txt"), b"v1").unwrap();
        fs::write(dir.join("delete_me.txt"), b"bye").unwrap();
        fs::write(dir.join("keep_me.txt"), b"stay").unwrap();

        let archive = make_zip(&[("a.txt", b"v2")]);
        let mut cursor = std::io::Cursor::new(&archive);

        // Unconfirmed update must fail before modifying target directory.
        let err = selective_update_from_reader(
            &mut cursor,
            archive.len() as u64,
            &dir,
            &SelectiveOptions::default(),
            &Progress::silent(),
        )
        .unwrap_err();
        assert!(matches!(err, UpdateError::DeletionNotConfirmed(_)));
        assert_eq!(fs::read(dir.join("a.txt")).unwrap(), b"v1");
        assert!(dir.join("delete_me.txt").exists());
        assert!(dir.join("keep_me.txt").exists());

        // Keeping one file and confirming deletes only the non-kept file.
        cursor.set_position(0);
        let events = Arc::new(Mutex::new(Vec::new()));
        let events_ref = Arc::clone(&events);
        let progress = Progress::new(move |ev| {
            events_ref.lock().unwrap().push(ev.clone());
        });
        let mut opts = SelectiveOptions::default();
        opts.deletion
            .keep_files
            .insert(PathBuf::from("keep_me.txt"));
        opts.deletion.confirm_delete = true;

        let report =
            selective_update_from_reader(&mut cursor, archive.len() as u64, &dir, &opts, &progress)
                .unwrap();

        assert_eq!(
            report.plan.delete_files,
            vec![PathBuf::from("delete_me.txt")]
        );
        assert_eq!(report.plan.kept_files, vec![PathBuf::from("keep_me.txt")]);
        assert_eq!(report.files_deleted, 1);
        assert_eq!(report.files_kept, vec![PathBuf::from("keep_me.txt")]);
        assert!(!dir.join("delete_me.txt").exists());
        assert_eq!(fs::read(dir.join("keep_me.txt")).unwrap(), b"stay");
        assert_eq!(fs::read(dir.join("a.txt")).unwrap(), b"v2");

        let events = events.lock().unwrap();
        assert!(events.iter().any(|e| matches!(
            e,
            UpdateEvent::DeletionWarning { files } if files == &vec![PathBuf::from("delete_me.txt")]
        )));
        assert!(events.iter().any(|e| matches!(
            e,
            UpdateEvent::FileKept { path } if path == &PathBuf::from("keep_me.txt")
        )));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn delete_orphans_rejects_path_traversal() {
        let parent = temp_dir("delete-traversal");
        let game_dir = parent.join("game");
        fs::create_dir_all(&game_dir).unwrap();
        let outside = parent.join("outside.txt");
        fs::write(&outside, b"must-not-delete").unwrap();

        let err = delete_orphans(
            &game_dir,
            &[PathBuf::from("../outside.txt")],
            &Progress::silent(),
        )
        .unwrap_err();
        assert!(matches!(err, UpdateError::UnsafeDeletePath(_)));
        assert!(outside.exists());

        let _ = fs::remove_dir_all(&parent);
    }

    #[test]
    fn optional_manifest_mode_is_off_by_default_and_records_when_enabled() {
        let dir = temp_dir("manifest-mode");
        let archive1 = make_zip(&[("a.txt", b"hello"), ("sub/b.txt", b"world")]);
        let mut cursor1 = std::io::Cursor::new(&archive1);

        // Default mode creates no manifest file.
        selective_update_from_reader(
            &mut cursor1,
            archive1.len() as u64,
            &dir,
            &SelectiveOptions::default(),
            &Progress::silent(),
        )
        .unwrap();
        assert!(!crate::manifest::InstallManifest::path(&dir).exists());

        // Enabled manifest mode records installed files.
        cursor1.set_position(0);
        let mut opts = SelectiveOptions {
            use_manifest: true,
            ..Default::default()
        };
        selective_update_from_reader(
            &mut cursor1,
            archive1.len() as u64,
            &dir,
            &opts,
            &Progress::silent(),
        )
        .unwrap();
        let loaded = crate::manifest::InstallManifest::load(&dir)
            .unwrap()
            .expect("manifest should be written when use_manifest=true");
        assert!(loaded.entries.contains_key(Path::new("a.txt")));
        assert!(loaded.entries.contains_key(Path::new("sub/b.txt")));

        // Subsequent update with a smaller archive still uses the same default
        // deletion warning/confirmation flow and ignores the manifest file itself.
        let archive2 = make_zip(&[("a.txt", b"hello")]);
        let mut cursor2 = std::io::Cursor::new(&archive2);
        let err = selective_update_from_reader(
            &mut cursor2,
            archive2.len() as u64,
            &dir,
            &opts,
            &Progress::silent(),
        )
        .unwrap_err();
        assert!(matches!(
            err,
            UpdateError::DeletionNotConfirmed(d) if d.files == vec![PathBuf::from("sub/b.txt")]
        ));

        cursor2.set_position(0);
        opts.deletion.confirm_delete = true;
        selective_update_from_reader(
            &mut cursor2,
            archive2.len() as u64,
            &dir,
            &opts,
            &Progress::silent(),
        )
        .unwrap();
        let updated = crate::manifest::InstallManifest::load(&dir)
            .unwrap()
            .unwrap();
        assert!(updated.entries.contains_key(Path::new("a.txt")));
        assert!(!updated.entries.contains_key(Path::new("sub/b.txt")));

        let _ = fs::remove_dir_all(&dir);
    }
}
