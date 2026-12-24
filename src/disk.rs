//! Free/total disk space queries for user-facing plan summaries.

use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DiskSpace {
    /// Bytes available to unprivileged users (`f_bavail`).
    pub available: u64,
    /// Total filesystem size.
    pub total: u64,
}

/// A single filesystem space operation in an update/install plan.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpaceOp {
    /// Replace an existing file (or create a new file if `old_size == 0`).
    Write { old_size: u64, new_size: u64 },
    /// Delete an orphaned/removed file.
    Delete { old_size: u64 },
}

/// Net permanent and temporary peak disk usage for a plan.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct DiskAccounting {
    /// Net permanent change in used bytes (can be negative when shrinking).
    pub net_change_bytes: i64,
    /// Temporary peak extra bytes needed in default atomic mode (includes
    /// `work_bytes` when working data shares the target filesystem).
    pub temporary_peak_bytes: u64,
    /// Peak extra bytes needed in non-atomic low-space mode (old/deleted
    /// files removed before writing new ones).
    pub low_space_peak_bytes: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct DiskBudgetOptions {
    /// Non-atomic low-space mode: removes old/deleted files before writing
    /// new ones so only roughly the net change in disk space is needed.
    pub low_space_mode: bool,
    /// Must be `true` when `low_space_mode` is enabled to acknowledge that
    /// an interruption during write can leave replaced files missing/corrupt.
    pub confirm_low_space_risk: bool,
    /// Optional override for available target filesystem bytes (used in tests).
    pub available_space_override: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum DiskBudgetError {
    #[error("insufficient free disk space: need {needed} bytes, only {available} bytes available")]
    Insufficient { needed: u64, available: u64 },
    #[error("low-space mode is non-atomic and requires explicit risk confirmation")]
    LowSpaceRiskNotConfirmed,
}

/// Compute net permanent change, atomic temporary peak, and low-space peak for
/// a sequence of writes followed by orphan deletions, plus optional `work_bytes`
/// (e.g. torrent work files on the same filesystem).
pub fn account_space(ops: &[SpaceOp], work_bytes: u64) -> DiskAccounting {
    let mut running_net: i128 = 0;
    let mut atomic_peak: i128 = 0;

    for op in ops {
        match *op {
            SpaceOp::Write { old_size, new_size } => {
                // Atomic write keeps the old file until the temp file is
                // complete and renamed into place.
                let during_write = running_net + i128::from(new_size);
                if during_write > atomic_peak {
                    atomic_peak = during_write;
                }
                running_net += i128::from(new_size) - i128::from(old_size);
            }
            SpaceOp::Delete { old_size } => {
                running_net -= i128::from(old_size);
            }
        }
    }

    // Low-space mode deletes orphans first, then removes each replaced file
    // before writing its replacement, so track the running peak in that order.
    let mut running_low: i128 = ops
        .iter()
        .filter_map(|op| match *op {
            SpaceOp::Delete { old_size } => Some(-i128::from(old_size)),
            SpaceOp::Write { .. } => None,
        })
        .sum();
    let mut low_peak: i128 = running_low.max(0);
    for op in ops {
        if let SpaceOp::Write { old_size, new_size } = *op {
            running_low += i128::from(new_size) - i128::from(old_size);
            if running_low > low_peak {
                low_peak = running_low;
            }
        }
    }

    let work = i128::from(work_bytes);
    let temporary_peak_bytes = (atomic_peak + work).max(0).min(i128::from(u64::MAX)) as u64;
    let low_space_peak_bytes = (low_peak + work).max(0).min(i128::from(u64::MAX)) as u64;
    let net_change_bytes = running_net.clamp(i128::from(i64::MIN), i128::from(i64::MAX)) as i64;

    DiskAccounting {
        net_change_bytes,
        temporary_peak_bytes,
        low_space_peak_bytes,
    }
}

/// Add rollback-history bytes that live on the target filesystem to an
/// accounting: the backup is permanent until cleanup and peaks alongside the
/// update's own temporary files.
pub fn add_persistent_bytes(acct: DiskAccounting, bytes: u64) -> DiskAccounting {
    let history = i128::from(bytes);
    let net = (i128::from(acct.net_change_bytes) + history)
        .clamp(i128::from(i64::MIN), i128::from(i64::MAX)) as i64;
    DiskAccounting {
        net_change_bytes: net,
        temporary_peak_bytes: acct.temporary_peak_bytes.saturating_add(bytes),
        low_space_peak_bytes: acct.low_space_peak_bytes.saturating_add(bytes),
    }
}

/// Bytes of free space required on the target filesystem for the chosen mode.
pub fn required_free_bytes(acct: DiskAccounting, low_space_mode: bool) -> u64 {
    if low_space_mode {
        acct.low_space_peak_bytes
    } else {
        acct.temporary_peak_bytes
    }
}

/// Verify that `available` bytes are enough for the chosen mode.
pub fn check_free_space(
    available: u64,
    acct: DiskAccounting,
    low_space_mode: bool,
) -> Result<(), DiskBudgetError> {
    let needed = required_free_bytes(acct, low_space_mode);
    if available < needed {
        Err(DiskBudgetError::Insufficient { needed, available })
    } else {
        Ok(())
    }
}

/// Low-space mode is non-atomic and must be explicitly confirmed.
pub fn validate_low_space(
    low_space_mode: bool,
    confirm_low_space_risk: bool,
) -> Result<(), DiskBudgetError> {
    if low_space_mode && !confirm_low_space_risk {
        Err(DiskBudgetError::LowSpaceRiskNotConfirmed)
    } else {
        Ok(())
    }
}

/// Validate low-space confirmation and check available space against the
/// required peak for `opts`.
pub fn enforce_budget(
    free_bytes: Option<u64>,
    acct: DiskAccounting,
    opts: &DiskBudgetOptions,
) -> Result<(), DiskBudgetError> {
    validate_low_space(opts.low_space_mode, opts.confirm_low_space_risk)?;
    if let Some(avail) = opts.available_space_override.or(free_bytes) {
        check_free_space(avail, acct, opts.low_space_mode)?;
    }
    Ok(())
}

/// Return `true` when `a` and `b` reside on the same filesystem.
#[cfg(unix)]
pub fn same_filesystem(a: &Path, b: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    let Ok(ma) = std::fs::metadata(existing_ancestor(a)) else {
        return false;
    };
    let Ok(mb) = std::fs::metadata(existing_ancestor(b)) else {
        return false;
    };
    ma.dev() == mb.dev()
}

#[cfg(not(unix))]
pub fn same_filesystem(_a: &Path, _b: &Path) -> bool {
    false
}

/// Find the nearest existing ancestor of `path` (so a not-yet-created install
/// directory still reports the filesystem it will live on).
fn existing_ancestor(path: &Path) -> PathBuf {
    let mut cur = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .unwrap_or_else(|_| PathBuf::from("."))
            .join(path)
    };
    while !cur.exists() {
        if !cur.pop() {
            return PathBuf::from("/");
        }
    }
    cur
}

/// Query free and total bytes for the filesystem containing `path`.
#[cfg(unix)]
pub fn disk_space_for_path(path: &Path) -> Option<DiskSpace> {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;

    let target = existing_ancestor(path);
    let c_path = CString::new(target.as_os_str().as_bytes()).ok()?;
    let mut vfs: libc::statvfs = unsafe { std::mem::zeroed() };
    let rc = unsafe { libc::statvfs(c_path.as_ptr(), &mut vfs) };
    if rc != 0 {
        return None;
    }
    let frsize = if vfs.f_frsize > 0 {
        vfs.f_frsize as u64
    } else {
        vfs.f_bsize as u64
    };
    let available = (vfs.f_bavail as u64).saturating_mul(frsize);
    let total = (vfs.f_blocks as u64).saturating_mul(frsize);
    Some(DiskSpace { available, total })
}

#[cfg(not(unix))]
pub fn disk_space_for_path(_path: &Path) -> Option<DiskSpace> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reports_space_for_existing_and_missing_paths() {
        let tmp = std::env::temp_dir();
        let some = disk_space_for_path(&tmp).expect("temp dir filesystem");
        assert!(some.total > 0);
        assert!(some.available <= some.total);
        let missing = tmp.join("gameup-disk-test-does-not-exist/sub/dir");
        let other = disk_space_for_path(&missing).expect("nearest ancestor filesystem");
        // Free space fluctuates between calls; the filesystem total must match.
        assert_eq!(other.total, some.total);
        assert!(other.available > 0);
    }

    const MIB: u64 = 1024 * 1024;
    const GIB: u64 = 1024 * MIB;

    #[test]
    fn replacing_large_file_has_small_net_change_and_large_temp_peak() {
        let old = 5 * GIB;
        let new = 5 * GIB + 100 * MIB;
        let acct = account_space(
            &[SpaceOp::Write {
                old_size: old,
                new_size: new,
            }],
            0,
        );
        assert_eq!(acct.net_change_bytes, (100 * MIB) as i64);
        assert_eq!(acct.temporary_peak_bytes, new);
        assert_eq!(acct.low_space_peak_bytes, 100 * MIB);
    }

    #[test]
    fn accounts_for_writes_and_later_deletions() {
        let ops = [
            SpaceOp::Write {
                old_size: 1000,
                new_size: 400,
            },
            SpaceOp::Write {
                old_size: 0,
                new_size: 500,
            },
            SpaceOp::Delete { old_size: 300 },
        ];
        let acct = account_space(&ops, 0);
        // 400 + 500 - 1000 - 300 = -400
        assert_eq!(acct.net_change_bytes, -400);
        // write 1 needs 400 free; after it, used drops by 600, so write 2
        // only needs 500 - 600 relative to start => peak remains 400.
        assert_eq!(acct.temporary_peak_bytes, 400);
        assert_eq!(acct.low_space_peak_bytes, 0);
    }

    #[test]
    fn temporary_peak_includes_growth_before_orphan_deletion() {
        let ops = [
            SpaceOp::Write {
                old_size: 0,
                new_size: 500,
            },
            SpaceOp::Write {
                old_size: 0,
                new_size: 500,
            },
            SpaceOp::Delete { old_size: 300 },
        ];
        let acct = account_space(&ops, 0);
        assert_eq!(acct.net_change_bytes, 700);
        assert_eq!(acct.temporary_peak_bytes, 1000);
        assert_eq!(acct.low_space_peak_bytes, 700);
        let with_work = account_space(&ops, 250);
        assert_eq!(with_work.temporary_peak_bytes, 1250);
    }

    #[test]
    fn default_mode_blocks_below_temporary_peak_and_low_space_needs_only_net() {
        let acct = DiskAccounting {
            net_change_bytes: (100 * MIB) as i64,
            temporary_peak_bytes: 5 * GIB,
            low_space_peak_bytes: 100 * MIB,
        };
        assert_eq!(required_free_bytes(acct, false), 5 * GIB);
        assert_eq!(required_free_bytes(acct, true), 100 * MIB);
        assert_eq!(
            check_free_space(GIB, acct, false),
            Err(DiskBudgetError::Insufficient {
                needed: 5 * GIB,
                available: GIB,
            })
        );
        assert_eq!(check_free_space(5 * GIB, acct, false), Ok(()));
        assert_eq!(check_free_space(150 * MIB, acct, true), Ok(()));
        assert_eq!(
            check_free_space(50 * MIB, acct, true),
            Err(DiskBudgetError::Insufficient {
                needed: 100 * MIB,
                available: 50 * MIB,
            })
        );
    }

    #[test]
    fn low_space_mode_requires_explicit_risk_confirmation() {
        assert_eq!(validate_low_space(false, false), Ok(()));
        assert_eq!(
            validate_low_space(true, false),
            Err(DiskBudgetError::LowSpaceRiskNotConfirmed)
        );
        assert_eq!(validate_low_space(true, true), Ok(()));
    }

    #[test]
    fn low_space_peak_tracks_intermediate_growth_before_later_shrink() {
        let ops = [
            SpaceOp::Write {
                old_size: 100,
                new_size: 1100,
            },
            SpaceOp::Write {
                old_size: 1000,
                new_size: 100,
            },
        ];
        let acct = account_space(&ops, 0);
        assert_eq!(acct.net_change_bytes, 100);
        assert_eq!(acct.low_space_peak_bytes, 1000);
    }
}
