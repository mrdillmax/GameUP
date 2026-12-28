//! Full-reinstall fallback for archives that cannot be updated selectively
//! (7z, RAR, or any forced reinstall).
//!
//! Flow:
//! 1. List the archive with 7-Zip and diff it against the installed game folder
//!    so the user can see every added / modified / removed file.
//! 2. Extract the whole archive into a sibling staging directory (so a failed
//!    extraction never damages the working install).
//! 3. Delete the previous game folder and atomically move the extracted tree
//!    into place.

use crate::diff::{self, DeletionNotConfirmed, DeletionOptions, DiffOptions};
use crate::disk::{self, DiskAccounting, DiskBudgetError, DiskBudgetOptions};
use crate::filter::{FilterError, FilterOptions};
use crate::history::{self, HistoryOptions};
use crate::manifest::ManifestError;
use crate::updater::{PlanSummary, Progress, UpdateEvent};
use crate::ziparch::ZipEntry;
use std::collections::{BTreeSet, HashMap};
use std::ffi::OsString;
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArchiveFormat {
    Zip,
    SevenZip,
    Rar,
}

impl ArchiveFormat {
    pub fn label(self) -> &'static str {
        match self {
            ArchiveFormat::Zip => "ZIP",
            ArchiveFormat::SevenZip => "7z",
            ArchiveFormat::Rar => "RAR",
        }
    }

    pub fn reinstall_reason(self) -> &'static str {
        match self {
            ArchiveFormat::Zip => {
                "full reinstall was requested; the old game folder is removed and the archive is unpacked fresh"
            }
            ArchiveFormat::SevenZip => {
                "selective piece-level update is not supported for 7z archives; \
                 the old game folder is removed and the archive is fully unpacked fresh"
            }
            ArchiveFormat::Rar => {
                "RAR archives are extracted with the external 7-Zip executable (no UnRAR library is \
                 linked or bundled, avoiding licensing issues); the old game folder is removed and \
                 the archive is fully unpacked fresh"
            }
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum ReinstallError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("{0}")]
    Unsupported(String),
    #[error(
        "required archive tool '{0}' was not found (install 7-Zip, or set GAMEUP_7Z to its path)"
    )]
    ToolMissing(String),
    #[error("failed to run archive tool '{tool}': {source}")]
    ToolSpawn {
        tool: String,
        #[source]
        source: std::io::Error,
    },
    #[error("'{tool}' failed (exit code {code:?}): {stderr}")]
    ToolFailed {
        tool: String,
        code: Option<i32>,
        stderr: String,
    },
    #[error("unexpected archive tool output: {0}")]
    UnexpectedOutput(String),
    #[error("diff error: {0}")]
    Diff(#[from] diff::DiffError),
    #[error(transparent)]
    DiskBudget(#[from] DiskBudgetError),
    #[error(transparent)]
    DeletionNotConfirmed(#[from] DeletionNotConfirmed),
    #[error(transparent)]
    Manifest(#[from] ManifestError),
    #[error(transparent)]
    History(#[from] history::HistoryError),
    #[error("unsafe path in keep/deletion list: '{0}'")]
    UnsafePath(PathBuf),
    #[error("filter error: {0}")]
    Filter(#[from] FilterError),
}

#[derive(Debug, Clone)]
pub struct ToolConfig {
    pub seven_zip: PathBuf,
}

impl Default for ToolConfig {
    fn default() -> Self {
        Self {
            seven_zip: std::env::var_os("GAMEUP_7Z")
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from("7z")),
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct ReinstallOptions {
    pub include_prefix: Option<String>,
    pub tools: ToolConfig,
    /// Deletion confirmation and keep-selection options.
    pub deletion: DeletionOptions,
    /// Optional opt-in manifest mode: record GameUP-installed files in
    /// `.gameup-manifest` (off by default).
    pub use_manifest: bool,
    /// Optional opt-in rollback history (off by default).
    pub history: HistoryOptions,
    /// Disk-space budget and low-space mode options.
    pub disk: DiskBudgetOptions,
    /// Optional opt-in include/exclude filters (off by default).
    pub filters: FilterOptions,
}

#[derive(Debug, Clone)]
pub struct ListedEntry {
    pub path: String,
    pub size: u64,
    pub crc32: Option<u32>,
    pub is_dir: bool,
}

#[derive(Debug, Clone)]
pub struct ReinstallPlan {
    pub format: ArchiveFormat,
    /// Changes relative to the current install (from the archive listing).
    pub plan: PlanSummary,
    pub total_entries: usize,
    pub total_uncompressed: u64,
    pub archive_size: u64,
    pub reason: String,
    /// Existing local files whose archive entries were excluded by the active
    /// filter; they are preserved across the staging swap.
    pub filtered_preserved: Vec<PathBuf>,
    /// Archive entries excluded by the active filter so extraction can remove
    /// them from the staging tree before the swap.
    pub filtered_out_paths: Vec<PathBuf>,
}

#[derive(Debug, Clone)]
pub struct ReinstallReport {
    pub plan: ReinstallPlan,
    pub extracted_entries: usize,
    pub extracted_bytes: u64,
    pub files_kept: Vec<PathBuf>,
}

mod apply;
mod format;
mod list;
mod plan;

pub use self::apply::reinstall_archive;
pub use self::format::{detect_format, detect_format_magic, format_from_name};
pub use self::list::list_archive;
pub use self::plan::plan_reinstall;
#[cfg(test)]
use self::format::validate_volume_set;
#[cfg(test)]
use self::list::{normalized_prefix, parse_7z_slt};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_7z_slt_blocks() {
        let text = "\
Path = Sub
Size = 0
Attributes = D drwxr-xr-x
CRC = 

Path = Sub/b.bin
Size = 7
Attributes = A -rw-r--r--
CRC = 30CB1101

Path = a.txt
Size = 5
Attributes = A -rw-r--r--
CRC = 3610A686
";
        let entries = parse_7z_slt(text).unwrap();
        assert_eq!(entries.len(), 3);
        assert!(entries[0].is_dir);
        assert_eq!(entries[0].path, "Sub");
        assert_eq!(entries[1].path, "Sub/b.bin");
        assert_eq!(entries[1].size, 7);
        assert_eq!(entries[1].crc32, Some(0x30CB1101));
        assert!(!entries[1].is_dir);
        assert_eq!(entries[2].crc32, Some(0x3610A686));
    }

    #[test]
    fn detects_archive_formats_from_magic() {
        assert_eq!(
            detect_format_magic(b"PK\x03\x04rest"),
            Some(ArchiveFormat::Zip)
        );
        assert_eq!(
            detect_format_magic(b"7z\xbc\xaf\x27\x1c"),
            Some(ArchiveFormat::SevenZip)
        );
        assert_eq!(
            detect_format_magic(b"Rar!\x1a\x07\x01\x00"),
            Some(ArchiveFormat::Rar)
        );
        assert_eq!(detect_format_magic(b"not an archive"), None);
    }

    #[test]
    fn recognizes_numbered_external_archive_formats_and_rejects_split_zip() {
        let dir = std::env::temp_dir().join(format!(
            "gameup-volume-format-test-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        let seven = dir.join("game.7z.001");
        fs::write(&seven, b"7z\xbc\xaf\x27\x1cdummy").unwrap();
        assert_eq!(detect_format(&seven).unwrap(), ArchiveFormat::SevenZip);

        let rar = dir.join("game.rar.001");
        fs::write(&rar, b"Rar!\x1a\x07\x01\x00dummy").unwrap();
        assert_eq!(detect_format(&rar).unwrap(), ArchiveFormat::Rar);

        let split_zip = dir.join("game.z04");
        fs::write(&split_zip, b"PK\x03\x04dummy").unwrap();
        let err = detect_format(&split_zip).unwrap_err();
        assert!(
            err.to_string().contains("split ZIP is not supported")
                && err.to_string().contains("game.z04"),
            "unexpected error: {err}"
        );

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn validates_numbered_7z_volume_sets() {
        let dir = std::env::temp_dir().join(format!(
            "gameup-volume-test-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        let first = dir.join("game.7z.001");
        fs::write(&first, b"volume 1").unwrap();
        fs::write(dir.join("game.7z.002"), b"volume 2").unwrap();

        assert!(validate_volume_set(&first).is_ok());

        fs::remove_file(dir.join("game.7z.002")).unwrap();
        fs::write(dir.join("game.7z.003"), b"volume 3").unwrap();
        let err = validate_volume_set(&first).unwrap_err();
        assert!(
            err.to_string().contains("missing archive volume")
                && err.to_string().contains("game.7z.002"),
            "unexpected error: {err}"
        );

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn normalizes_prefix() {
        assert_eq!(normalized_prefix(Some("Game/")), Some("Game".into()));
        assert_eq!(normalized_prefix(Some("/Game")), Some("Game".into()));
        assert_eq!(normalized_prefix(Some("")), None);
        assert_eq!(normalized_prefix(None), None);
    }

    #[test]
    fn reinstall_budget_blocks_below_peak_and_requires_low_space_confirmation() {
        let dir =
            std::env::temp_dir().join(format!("gameup-reinstall-budget-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let archive = dir.join("game.7z");
        fs::write(&archive, b"7z\xbc\xaf\x27\x1cdummy").unwrap();
        let game_dir = dir.join("game");
        fs::create_dir_all(&game_dir).unwrap();
        fs::write(game_dir.join("old.bin"), vec![0u8; 4096]).unwrap();

        let acct = DiskAccounting {
            net_change_bytes: 512,
            temporary_peak_bytes: 4608,
            low_space_peak_bytes: 512,
        };
        let default_opts = DiskBudgetOptions {
            available_space_override: Some(1024),
            ..Default::default()
        };
        assert_eq!(
            disk::enforce_budget(Some(1024), acct, &default_opts),
            Err(DiskBudgetError::Insufficient {
                needed: 4608,
                available: 1024,
            })
        );
        let unconfirmed_low = DiskBudgetOptions {
            low_space_mode: true,
            confirm_low_space_risk: false,
            available_space_override: Some(1024),
        };
        assert_eq!(
            disk::enforce_budget(Some(1024), acct, &unconfirmed_low),
            Err(DiskBudgetError::LowSpaceRiskNotConfirmed)
        );
        let confirmed_low = DiskBudgetOptions {
            low_space_mode: true,
            confirm_low_space_risk: true,
            available_space_override: Some(1024),
        };
        assert_eq!(
            disk::enforce_budget(Some(1024), acct, &confirmed_low),
            Ok(())
        );
        let _ = fs::remove_dir_all(&dir);
    }
}
