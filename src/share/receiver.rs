//! Share receiver: verified piece access, atomic file writes, deletions, and reports.

use super::*;
use super::metadata::{emit_metadata, open_share_session};
use super::planning::{
    history_changed_paths, local_regular_metadata, piece_len,
    plan_with_local_matches, read_local_piece_if_complete,
};


pub(super) struct PieceSource<'a> {
    fetcher: &'a mut PieceFetcher,
    meta: &'a TorrentMeta,
    verified: HashSet<usize>,
    local_cache: Option<(usize, Vec<u8>)>,
}

pub(super) fn verify_downloaded_piece(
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
    pub(super) fn piece_bytes(&mut self, piece: usize) -> Result<&[u8], ShareError> {
        if !self.verified.contains(&piece) {
            let data = self.fetcher.read_piece(piece)?;
            verify_downloaded_piece(self.meta, piece, data)?;
            self.verified.insert(piece);
        }
        Ok(self.fetcher.read_piece(piece)?)
    }

    /// Re-read and hash a locally reused piece before trusting its bytes, so
    /// a file changed during a long download cannot be written unreviewed.
    pub(super) fn local_piece_bytes(&mut self, piece: usize, target: &Path) -> Result<&[u8], ShareError> {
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
pub(super) fn visit_desired(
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

pub(super) fn desired_matches_local(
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
pub(super) fn ensure_target_root(target: &Path) -> Result<(), ShareError> {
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
pub(super) fn ensure_safe_parent(root: &Path, rel: &Path, create: bool) -> Result<PathBuf, ShareError> {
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
pub(super) fn prepare_file_target(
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

pub(super) fn write_share_file_atomic(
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

pub(super) fn delete_share_orphans(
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
pub(super) fn delete_conflicting_orphans(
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

