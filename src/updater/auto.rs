//! Torrent update strategy selection: selective ZIP or full reinstall.

use super::update::{
    discard_resume, open_reader, reader_io_error, resume_location,
    selective_update_from_reader_with_work, transfer_stats,
};
use super::*;

/// Result of [`update_from_torrent_auto`].
#[derive(Debug)]
pub enum UpdateOutcome {
    Selective(UpdateReport),
    Reinstall(ReinstallReport),
}

/// Update from a torrent, choosing the strategy from the archive's filename
/// extension (falling back to leading magic bytes only for unknown names):
/// ZIP archives get the selective piece-level update; 7z/RAR archives and
/// `force_reinstall` are fully downloaded (all pieces) and then cleanly
/// reinstalled because they cannot be selectively extracted.
pub fn update_from_torrent_auto(
    spec: TorrentSourceSpec,
    config: TorrentConfig,
    game_dir: &Path,
    options: &SelectiveOptions,
    reinstall_options: &ReinstallOptions,
    force_reinstall: bool,
    progress: &Progress,
) -> Result<UpdateOutcome, UpdateError> {
    let save_dir = config.save_dir.clone();
    let cancel = config.cancel.clone();
    let mut reader = open_reader(spec, config)?;
    let storage_dir = reader.save_dir.clone();
    let resume = resume_location(&reader);
    let piece_length = reader.piece_length;
    let total_pieces = reader.num_pieces;
    let archive_len = reader.total_size;
    progress.emit(&UpdateEvent::TorrentMetadata {
        archive_size: archive_len,
        piece_length,
        pieces_total: total_pieces,
    });

    // Prefer the torrent's file name so a normal `.zip` torrent does not have
    // to fetch piece 0 just to probe the archive format.
    let format = match reinstall::format_from_name(&reader.file_name) {
        Some(f) => f,
        None => {
            let mut magic = [0u8; 6];
            let n = reader
                .read(&mut magic)
                .map_err(|err| reader_io_error(cancel.as_deref(), err))?;
            reader.seek(SeekFrom::Start(0))?;
            reinstall::detect_format_magic(&magic[..n]).ok_or_else(|| {
                UpdateError::UnsupportedArchive(
                    "the torrent's file is not a recognized archive (expected ZIP, 7z or RAR)"
                        .into(),
                )
            })?
        }
    };

    if format == ArchiveFormat::Zip && !force_reinstall {
        let result = selective_update_from_reader_with_work(
            &mut reader,
            archive_len,
            game_dir,
            options,
            Some(&storage_dir),
            cancel.as_deref(),
            progress,
        );
        let transfer = transfer_stats(&mut reader, archive_len, piece_length, total_pieces);
        let mut report = result?;
        report.torrent = Some(transfer);
        drop(reader);
        discard_resume(resume)?;
        return Ok(UpdateOutcome::Selective(report));
    }

    // --- Non-ZIP: download everything, then clean reinstall ----------------
    progress.emit(&UpdateEvent::ReinstallDownload {
        archive_size: archive_len,
        format: format.label().to_string(),
    });
    let full_path = save_dir.join(format!("{}.full-{}", reader.file_name, std::process::id()));
    let download = (|| -> Result<(), UpdateError> {
        let mut out = File::create(&full_path)?;
        let mut buf = vec![0u8; 1024 * 1024];
        loop {
            let n = reader
                .read(&mut buf)
                .map_err(|err| reader_io_error(cancel.as_deref(), err))?;
            if n == 0 {
                break;
            }
            out.write_all(&buf[..n])?;
        }
        out.flush()?;
        out.sync_all()?;
        Ok(())
    })();
    if let Err(err) = download {
        let _ = fs::remove_file(&full_path);
        return Err(err);
    }
    drop(reader);
    let reinstall_result =
        reinstall::reinstall_archive(&full_path, game_dir, reinstall_options, progress);
    let _ = fs::remove_file(&full_path);
    let report = reinstall_result?;
    discard_resume(resume)?;
    Ok(UpdateOutcome::Reinstall(report))
}
