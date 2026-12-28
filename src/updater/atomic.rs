//! Atomic sibling temporary writes and empty-directory cleanup.

use super::*;

/// Create a new sibling temporary file without clobbering an existing path
/// (for example a user-kept file that happens to have the temp name). The
/// standard `.<name>.gameup.tmp` name is used when free; otherwise a unique
/// fallback with the same suffix is created.
pub(crate) fn create_sibling_temp(
    parent: &Path,
    file_name: &str,
) -> std::io::Result<(PathBuf, File)> {
    let standard = parent.join(format!(".{file_name}.gameup.tmp"));
    match OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&standard)
    {
        Ok(file) => return Ok((standard, file)),
        Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => {}
        Err(err) => return Err(err),
    }
    static NEXT_TEMP: AtomicU64 = AtomicU64::new(0);
    for _ in 0..1024 {
        let id = NEXT_TEMP.fetch_add(1, Ordering::Relaxed);
        let tmp = parent.join(format!(
            ".{file_name}.{}.{id}.gameup.tmp",
            std::process::id()
        ));
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp)
        {
            Ok(file) => return Ok((tmp, file)),
            Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(err) => return Err(err),
        }
    }
    Err(std::io::Error::new(
        std::io::ErrorKind::AlreadyExists,
        "could not create a unique temporary sibling file",
    ))
}

/// Write one entry to `target` via a temporary sibling file: stream-decompress,
/// verify size + CRC32, flush, then rename atomically. On any failure the temp
/// file is removed and an existing `target` is left untouched.
pub fn write_entry_atomic<R: Read + Seek>(
    reader: &mut R,
    entry: &ZipEntry,
    target: &Path,
    display_path: &Path,
) -> Result<u64, UpdateError> {
    let parent = target.parent().unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent)?;
    let file_name = target
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "entry".into());
    let (tmp, mut f) = create_sibling_temp(parent, &file_name).map_err(|err| {
        UpdateError::FileFailed {
            path: display_path.to_path_buf(),
            message: err.to_string(),
        }
    })?;

    let result = (|| -> Result<u64, ZipError> {
        let (written, _crc) = ziparch::extract_entry_to(reader, entry, &mut f)?;
        f.flush()?;
        f.sync_all()?;
        Ok(written)
    })();

    match result {
        Ok(written) => {
            if let Err(e) = fs::rename(&tmp, target) {
                let _ = fs::remove_file(&tmp);
                return Err(UpdateError::FileFailed {
                    path: display_path.to_path_buf(),
                    message: format!("rename failed: {e}"),
                });
            }
            Ok(written)
        }
        Err(e) => {
            let _ = fs::remove_file(&tmp);
            Err(UpdateError::FileFailed {
                path: display_path.to_path_buf(),
                message: e.to_string(),
            })
        }
    }
}

pub(crate) fn prune_empty_dirs(game_dir: &Path, mut dir: Option<&Path>) {
    while let Some(d) = dir {
        if d == game_dir || !d.starts_with(game_dir) {
            break;
        }
        match fs::read_dir(d) {
            Ok(mut entries) => {
                if entries.next().is_some() {
                    break;
                }
            }
            Err(_) => break,
        }
        if fs::remove_dir(d).is_err() {
            break;
        }
        dir = d.parent();
    }
}
