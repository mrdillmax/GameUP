//! Shared low-level filesystem helpers with identical semantics.

use std::fs;
use std::io;
use std::path::Path;

/// Remove `path` as a file, symlink, or recursively as a real directory.
/// A missing path is treated as already removed.
pub(crate) fn remove_path_if_exists(path: &Path) -> io::Result<()> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.is_dir() && !meta.file_type().is_symlink() => fs::remove_dir_all(path),
        Ok(_) => fs::remove_file(path),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(err) => Err(err),
    }
}
