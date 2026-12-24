//! Step 2: Local Directory Diff Engine.
//!
//! Walks the installed game folder, CRC32s existing files, compares them with
//! the archive's Central Directory entries and reports which entries need to be
//! downloaded, plus (optionally) orphaned local files not present in the archive.

use crate::filter::{FilterError, FilterOptions};
use crate::ziparch::{ZipEntry, ZipError};
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::fs::File;
use std::io::{BufReader, Read};
use std::path::{Component, Path, PathBuf};

#[derive(Debug, thiserror::Error)]
pub enum DiffError {
    #[error("I/O error at '{path}': {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("archive entry has an unsafe path: {0}")]
    UnsafeEntryPath(String),
    #[error(transparent)]
    Zip(#[from] ZipError),
    #[error("filter error: {0}")]
    Filter(#[from] FilterError),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChangeReason {
    /// File does not exist locally.
    Missing,
    /// Local file exists but has a different uncompressed size.
    SizeMismatch { local_size: u64 },
    /// Same size, but CRC32 differs.
    CrcMismatch { local_crc32: u32 },
}

#[derive(Debug, Clone)]
pub struct ChangedEntry {
    pub entry: ZipEntry,
    /// Path relative to the game root (archive `include_prefix` stripped).
    pub local_path: PathBuf,
    pub reason: ChangeReason,
}

impl ChangedEntry {
    /// Existing local file size in bytes (0 if missing or non-file).
    pub fn old_size(&self) -> u64 {
        match self.reason {
            ChangeReason::Missing => 0,
            ChangeReason::SizeMismatch { local_size } => local_size,
            ChangeReason::CrcMismatch { .. } => self.entry.uncompressed_size,
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct DeleteList {
    /// Orphaned local files (relative to the game root), sorted.
    pub files: Vec<PathBuf>,
    /// Byte size of each orphaned file, aligned with `files`.
    pub sizes: Vec<u64>,
}

/// User choices for handling local files absent from the new archive.
#[derive(Debug, Clone, Default)]
pub struct DeletionOptions {
    /// Relative paths (under the target root) the user chose to keep instead
    /// of deleting.
    pub keep_files: BTreeSet<PathBuf>,
    /// Explicit confirmation to delete the non-kept missing local files.
    pub confirm_delete: bool,
}

#[derive(Debug, Clone, thiserror::Error)]
#[error(
    "deletion of {} local file(s) absent from the archive requires confirmation (or choose files to keep): {}",
    files.len(),
    format_preview(files)
)]
pub struct DeletionNotConfirmed {
    pub files: Vec<PathBuf>,
}

fn format_preview(files: &[PathBuf]) -> String {
    let mut parts: Vec<String> = files
        .iter()
        .take(5)
        .map(|p| p.display().to_string())
        .collect();
    if files.len() > 5 {
        parts.push(format!("... (+{} more)", files.len() - 5));
    }
    parts.join(", ")
}

/// Return `true` if `path` is a non-empty relative path with only normal
/// components (no `..`, root, or prefix), so it cannot escape the target root.
pub fn is_safe_relative_path(path: &Path) -> bool {
    let mut has_component = false;
    for comp in path.components() {
        match comp {
            Component::Normal(_) => has_component = true,
            _ => return false,
        }
    }
    has_component
}

/// Split `delete_list` into `(to_delete, kept)` according to `keep_files`.
pub fn partition_delete_list(
    delete_list: &DeleteList,
    keep_files: &BTreeSet<PathBuf>,
) -> (DeleteList, Vec<PathBuf>) {
    let mut to_delete = DeleteList::default();
    let mut kept = Vec::new();
    for (file, &size) in delete_list.files.iter().zip(&delete_list.sizes) {
        if keep_files.contains(file) {
            kept.push(file.clone());
        } else {
            to_delete.files.push(file.clone());
            to_delete.sizes.push(size);
        }
    }
    (to_delete, kept)
}

/// Require explicit confirmation whenever non-kept files are scheduled for
/// deletion.
pub fn enforce_deletion_confirmation(
    delete_files: &[PathBuf],
    confirm_delete: bool,
) -> Result<(), DeletionNotConfirmed> {
    if !delete_files.is_empty() && !confirm_delete {
        return Err(DeletionNotConfirmed {
            files: delete_files.to_vec(),
        });
    }
    Ok(())
}

#[derive(Debug, Clone, Default)]
pub struct DiffOptions {
    /// Only consider archive entries under this directory prefix (e.g.
    /// `"Crime Simulator/"`) and strip it when mapping to local paths.
    /// `None` maps the archive root onto the game root.
    pub include_prefix: Option<String>,
    /// Populate [`DeleteList`] with local files that are not in the archive.
    pub compute_delete_list: bool,
    /// Optional include/exclude glob filters for archive entries (off by
    /// default). Filtered-out entries still count as expected files so local
    /// copies are never deleted merely because a filter skipped them.
    pub filters: FilterOptions,
}

#[derive(Debug)]
pub struct DiffManifest {
    /// Entries that must be downloaded, in Central Directory order.
    pub changed: Vec<ChangedEntry>,
    /// Number of archive entries verified as identical on disk.
    pub unchanged_count: usize,
    /// Archive entries skipped because they are directories or outside the
    /// configured prefix.
    pub skipped_count: usize,
    pub delete_list: DeleteList,
}

impl DiffManifest {
    pub fn total_download_bytes(&self) -> u64 {
        self.changed.iter().map(|c| c.entry.compressed_size).sum()
    }
}

/// Compute the CRC32 of a file, streaming it in 128 KiB chunks.
pub fn file_crc32(path: &Path) -> Result<(u32, u64), DiffError> {
    let file = File::open(path).map_err(|source| DiffError::Io {
        path: path.to_path_buf(),
        source,
    })?;
    let mut reader = BufReader::with_capacity(128 * 1024, file);
    let mut hasher = crc32fast::Hasher::new();
    let mut buf = vec![0u8; 128 * 1024];
    let mut total = 0u64;
    loop {
        let n = reader.read(&mut buf).map_err(|source| DiffError::Io {
            path: path.to_path_buf(),
            source,
        })?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
        total += n as u64;
    }
    Ok((hasher.finalize(), total))
}

/// Resolve an explicit archive prefix or detect one obvious single root.
/// A prefix is detected only when every file entry belongs to the same
/// top-level directory; root-level files and multi-root layouts return `None`.
pub fn resolve_archive_prefix(explicit: Option<&str>, names: &[&str]) -> Option<String> {
    if let Some(prefix) = explicit {
        return normalize_prefix(Some(prefix));
    }

    let mut root: Option<String> = None;
    for name in names {
        let normalized = name.replace('\\', "/");
        if normalized.is_empty() || normalized.ends_with('/') {
            continue;
        }
        let (first, rest) = normalized.split_once('/')?;
        if first.is_empty() || first == "." || first == ".." || rest.is_empty() {
            return None;
        }
        match &root {
            Some(current) if current != first => return None,
            None => root = Some(first.to_string()),
            _ => {}
        }
    }

    root.map(|first| format!("{first}/"))
}

fn normalize_prefix(prefix: Option<&str>) -> Option<String> {
    let p = prefix?.replace('\\', "/");
    let p = p.trim_start_matches('/');
    if p.is_empty() {
        return None;
    }
    let p = if p.ends_with('/') {
        p.to_string()
    } else {
        format!("{p}/")
    };
    Some(p)
}

/// Map an archive entry name to a safe relative local path.
/// Returns `Ok(None)` when the entry is filtered out by `include_prefix`.
pub(crate) fn map_entry_path(
    name: &str,
    prefix: Option<&str>,
) -> Result<Option<PathBuf>, DiffError> {
    let normalized = name.replace('\\', "/");
    let rest = match prefix {
        Some(prefix) => match normalized.strip_prefix(prefix) {
            Some(rest) => rest,
            None => return Ok(None),
        },
        None => normalized.as_str(),
    };
    if rest.is_empty() || rest.ends_with('/') {
        return Ok(None); // directory entry
    }
    // Reject absolute paths, drive letters, `..`, and empty/`.` components.
    if rest.starts_with('/') || rest.contains(':') || rest.contains('\0') {
        return Err(DiffError::UnsafeEntryPath(name.to_string()));
    }
    let mut out = PathBuf::new();
    for comp in rest.split('/') {
        match comp {
            "" | "." => continue,
            ".." => return Err(DiffError::UnsafeEntryPath(name.to_string())),
            _ => out.push(comp),
        }
    }
    if out.as_os_str().is_empty() || out.components().any(|c| !matches!(c, Component::Normal(_))) {
        return Err(DiffError::UnsafeEntryPath(name.to_string()));
    }
    Ok(Some(out))
}

/// Build an [`crate::manifest::InstallManifest`] from archive entries under `include_prefix`
/// that pass the optional include/exclude filters.
pub fn build_install_manifest(
    entries: &[ZipEntry],
    include_prefix: Option<&str>,
    filters: &FilterOptions,
) -> Result<crate::manifest::InstallManifest, DiffError> {
    let prefix = normalize_prefix(include_prefix);
    let matcher = filters.matcher()?;
    let mut manifest = crate::manifest::InstallManifest::default();
    for entry in entries {
        let Some(rel) = map_entry_path(&entry.filename, prefix.as_deref())? else {
            continue;
        };
        if !matcher.allows(&rel) {
            continue;
        }
        manifest.entries.insert(
            rel.clone(),
            crate::manifest::ManifestEntry {
                path: rel,
                size: entry.uncompressed_size,
                crc32: entry.crc32,
            },
        );
    }
    Ok(manifest)
}

/// Compare `entries` (from the ZIP Central Directory) against the game folder.
pub fn diff_archive(
    entries: &[ZipEntry],
    game_dir: &Path,
    options: &DiffOptions,
) -> Result<DiffManifest, DiffError> {
    let prefix = normalize_prefix(options.include_prefix.as_deref());
    let prefix = prefix.as_deref();
    let matcher = options.filters.matcher()?;

    let mut changed = Vec::new();
    let mut unchanged_count = 0usize;
    let mut skipped_count = 0usize;
    let mut expected_files: HashSet<PathBuf> = HashSet::new();

    for entry in entries {
        let rel = match map_entry_path(&entry.filename, prefix)? {
            Some(rel) => rel,
            None => {
                skipped_count += 1;
                continue;
            }
        };
        // Filtered-out entries are still part of the archive's expected set:
        // skipping them must never turn a local copy into a deletion target.
        expected_files.insert(rel.clone());
        if !matcher.allows(&rel) {
            skipped_count += 1;
            continue;
        }
        let local_path = game_dir.join(&rel);

        let meta = match std::fs::symlink_metadata(&local_path) {
            Ok(m) => m,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                changed.push(ChangedEntry {
                    entry: entry.clone(),
                    local_path: rel,
                    reason: ChangeReason::Missing,
                });
                continue;
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotADirectory => {
                changed.push(ChangedEntry {
                    entry: entry.clone(),
                    local_path: rel,
                    reason: ChangeReason::Missing,
                });
                continue;
            }
            Err(source) => {
                return Err(DiffError::Io {
                    path: local_path,
                    source,
                });
            }
        };

        if !meta.is_file() || meta.len() != entry.uncompressed_size {
            changed.push(ChangedEntry {
                entry: entry.clone(),
                local_path: rel,
                reason: ChangeReason::SizeMismatch {
                    local_size: if meta.is_file() { meta.len() } else { 0 },
                },
            });
            continue;
        }

        let (crc, _size) = file_crc32(&local_path)?;
        if crc != entry.crc32 {
            changed.push(ChangedEntry {
                entry: entry.clone(),
                local_path: rel,
                reason: ChangeReason::CrcMismatch { local_crc32: crc },
            });
        } else {
            unchanged_count += 1;
        }
    }

    let delete_list = if options.compute_delete_list {
        build_delete_list(game_dir, &expected_files)?
    } else {
        DeleteList::default()
    };

    Ok(DiffManifest {
        changed,
        unchanged_count,
        skipped_count,
        delete_list,
    })
}

pub(crate) fn build_delete_list(
    game_dir: &Path,
    expected: &HashSet<PathBuf>,
) -> Result<DeleteList, DiffError> {
    let mut orphans = BTreeMap::new();
    if game_dir.is_dir() {
        walk_files(game_dir, game_dir, &mut orphans)?;
    }
    let mut files = Vec::new();
    let mut sizes = Vec::new();
    for (rel, size) in orphans {
        if !expected.contains(&rel) {
            files.push(rel);
            sizes.push(size);
        }
    }
    Ok(DeleteList { files, sizes })
}

fn walk_files(root: &Path, dir: &Path, out: &mut BTreeMap<PathBuf, u64>) -> Result<(), DiffError> {
    let io_err = |path: &Path, source| DiffError::Io {
        path: path.to_path_buf(),
        source,
    };
    for item in std::fs::read_dir(dir).map_err(|e| io_err(dir, e))? {
        let item = item.map_err(|e| io_err(dir, e))?;
        let path = item.path();
        let file_type = item.file_type().map_err(|e| io_err(&path, e))?;
        if file_type.is_dir() {
            walk_files(root, &path, out)?;
        } else if file_type.is_file() || file_type.is_symlink() {
            let rel = path
                .strip_prefix(root)
                .map_err(|_| DiffError::UnsafeEntryPath(path.display().to_string()))?
                .to_path_buf();
            if rel == Path::new(crate::manifest::MANIFEST_FILENAME) {
                continue;
            }
            let size = if file_type.is_symlink() {
                0
            } else {
                item.metadata().map_err(|e| io_err(&path, e))?.len()
            };
            out.insert(rel, size);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ziparch::ZipArchive;
    use std::io::Write;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("gameup-diff-test-{}-{tag}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn build_zip(path: &Path, files: &[(&str, &[u8])]) {
        let file = File::create(path).unwrap();
        let mut zw = zip::ZipWriter::new(file);
        for (name, data) in files {
            let opts = zip::write::SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Deflated);
            zw.start_file(*name, opts).unwrap();
            zw.write_all(data).unwrap();
        }
        zw.finish().unwrap();
    }

    fn write_file(root: &Path, rel: &str, data: &[u8]) {
        let path = root.join(rel);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).unwrap();
        }
        std::fs::write(path, data).unwrap();
    }

    #[test]
    fn resolves_explicit_prefix_and_auto_detects_only_a_single_root() {
        assert_eq!(
            resolve_archive_prefix(Some("Game"), &["Game/a.txt", "Game/sub/b.txt"]),
            Some("Game/".to_string())
        );
        assert_eq!(
            resolve_archive_prefix(None, &["App/a.txt", "App/sub/b.txt"]),
            Some("App/".to_string())
        );
        assert_eq!(
            resolve_archive_prefix(None, &["App/a.txt", "Docs/readme.txt"]),
            None
        );
        assert_eq!(resolve_archive_prefix(None, &["a.txt", "b.txt"]), None);
    }

    #[test]
    fn one_unchanged_one_modified_one_new_yields_two_changes() {
        let dir = temp_dir("basic");
        let zip_path = dir.join("game.zip");
        let game_dir = dir.join("installed");

        let unchanged = b"same content in archive and on disk".repeat(20);
        let modified_new = b"brand new version of the modified file".repeat(10);
        // Same length as the archive version, different bytes => CrcMismatch.
        let modified_old = vec![b'X'; modified_new.len()];
        let new_file = b"this file only exists in the archive".repeat(5);

        build_zip(
            &zip_path,
            &[
                ("Game/unchanged.txt", &unchanged),
                ("Game/modified.txt", &modified_new),
                ("Game/sub/new.txt", &new_file),
            ],
        );
        write_file(&game_dir, "unchanged.txt", &unchanged);
        write_file(&game_dir, "modified.txt", &modified_old);
        write_file(&game_dir, "orphan.txt", b"not in archive");

        let archive = ZipArchive::open(&zip_path).unwrap();
        let manifest = diff_archive(
            &archive.entries,
            &game_dir,
            &DiffOptions {
                include_prefix: Some("Game/".into()),
                compute_delete_list: false,
                filters: FilterOptions::default(),
            },
        )
        .unwrap();

        let changed: Vec<_> = manifest
            .changed
            .iter()
            .map(|c| (c.local_path.clone(), c.reason))
            .collect();
        assert_eq!(changed.len(), 2, "got {changed:?}");
        assert_eq!(changed[0].0, PathBuf::from("modified.txt"));
        assert!(matches!(changed[0].1, ChangeReason::CrcMismatch { .. }));
        assert_eq!(changed[1].0, PathBuf::from("sub/new.txt"));
        assert_eq!(changed[1].1, ChangeReason::Missing);
        assert_eq!(manifest.unchanged_count, 1);
        assert!(manifest.delete_list.files.is_empty());
        assert_eq!(
            manifest.changed[0].entry.filename, "Game/modified.txt",
            "ChangedEntry keeps the original archive entry"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn size_mismatch_and_orphan_delete_list() {
        let dir = temp_dir("size");
        let zip_path = dir.join("game.zip");
        let game_dir = dir.join("installed");

        build_zip(
            &zip_path,
            &[
                ("a.txt", b"short"),
                ("b.txt", b"archive version of b"),
                ("nested/c.txt", b"nested c"),
            ],
        );
        // a.txt is longer locally => SizeMismatch
        write_file(&game_dir, "a.txt", b"much longer local file");
        // b.txt differs only in content but same length => CrcMismatch
        write_file(&game_dir, "b.txt", b"ARCHIVE VERSION OF B");
        // c.txt missing => Missing
        // orphans
        write_file(&game_dir, "orphan1.txt", b"x");
        write_file(&game_dir, "sub/orphan2.txt", b"y");

        let archive = ZipArchive::open(&zip_path).unwrap();
        let manifest = diff_archive(
            &archive.entries,
            &game_dir,
            &DiffOptions {
                include_prefix: None,
                compute_delete_list: true,
                filters: FilterOptions::default(),
            },
        )
        .unwrap();

        assert_eq!(manifest.changed.len(), 3);
        assert!(matches!(
            manifest.changed[0].reason,
            ChangeReason::SizeMismatch { local_size: 22 }
        ));
        assert!(matches!(
            manifest.changed[1].reason,
            ChangeReason::CrcMismatch { .. }
        ));
        assert_eq!(manifest.changed[2].reason, ChangeReason::Missing);
        assert_eq!(
            manifest.delete_list.files,
            vec![
                PathBuf::from("orphan1.txt"),
                PathBuf::from("sub/orphan2.txt")
            ]
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn rejects_zip_slip_paths_and_filters_prefix() {
        assert!(matches!(
            map_entry_path("../evil.txt", None),
            Err(DiffError::UnsafeEntryPath(_))
        ));
        assert!(matches!(
            map_entry_path("/abs.txt", None),
            Err(DiffError::UnsafeEntryPath(_))
        ));
        assert!(matches!(
            map_entry_path("C:/win.txt", None),
            Err(DiffError::UnsafeEntryPath(_))
        ));
        assert_eq!(
            map_entry_path("Game/ok.txt", Some("Game/")).unwrap(),
            Some(PathBuf::from("ok.txt"))
        );
        assert_eq!(map_entry_path("Other/ok.txt", Some("Game/")).unwrap(), None);
        assert_eq!(map_entry_path("Game/dir/", Some("Game/")).unwrap(), None);
        // backslashes normalized
        assert_eq!(
            map_entry_path("Game\\sub\\ok.txt", Some("Game/")).unwrap(),
            Some(PathBuf::from("sub").join("ok.txt"))
        );
    }
}
