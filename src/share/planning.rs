//! Receiver planning: local piece hashing, change detection, and disk budgeting.

use super::*;
use super::metadata::{emit_metadata, open_share_session};


pub(super) fn piece_len(meta: &TorrentMeta, piece: usize) -> u64 {
    let start = piece as u64 * meta.piece_length;
    (meta.total_size - start).min(meta.piece_length)
}

pub(super) fn file_piece_range(file: &FileMeta, piece_length: u64) -> std::ops::Range<usize> {
    if file.size == 0 {
        return 0..0;
    }
    let first = (file.offset / piece_length) as usize;
    let last = ((file.offset + file.size - 1) / piece_length) as usize;
    first..last + 1
}

/// Metadata of an existing regular local file (not a directory or symlink).
/// Missing paths and non-directory parents count as absent.
pub(super) fn local_regular_metadata(path: &Path) -> Result<Option<std::fs::Metadata>, ShareError> {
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
pub(super) fn read_local_piece_if_complete(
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
pub(super) fn local_piece_matches(meta: &TorrentMeta, target: &Path) -> Result<Vec<bool>, ShareError> {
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

pub(super) struct PlanWithLocalMatches {
    pub(super) plan: SharePlan,
    pub(super) local_match: Vec<bool>,
}

pub(super) fn history_changed_paths(changed: &[ShareFileChange], use_manifest: bool) -> Vec<PathBuf> {
    let mut paths: Vec<PathBuf> = changed.iter().map(|change| change.path.clone()).collect();
    if use_manifest {
        paths.push(PathBuf::from(crate::manifest::MANIFEST_FILENAME));
    }
    paths
}

pub(super) fn plan_with_local_matches(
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

