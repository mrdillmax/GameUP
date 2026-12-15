//! Free/total disk space queries for user-facing plan summaries.

use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DiskSpace {
    /// Bytes available to unprivileged users (`f_bavail`).
    pub available: u64,
    /// Total filesystem size.
    pub total: u64,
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
}
