//! Torrent creation and metadata hashing helpers backed by the C ABI shim.

use super::*;

/// Build a multi-file v1 `.torrent` from files relative to `base_dir`.
/// Each path in `rel_paths` is relative to `base_dir` and includes the torrent
/// root directory as its first component (e.g. `("pack", "pack/a.txt")`).
/// `piece_size == 0` lets libtorrent choose automatically.
pub fn create_torrent_from_files(
    base_dir: &Path,
    rel_paths: &[String],
    piece_size: u32,
) -> Result<Vec<u8>, LtError> {
    if rel_paths.is_empty() {
        return Err(LtError::msg("no files to add to the torrent"));
    }
    let base = path_cstring(base_dir)?;
    let c_paths: Vec<CString> = rel_paths
        .iter()
        .map(|p| CString::new(p.as_bytes()).map_err(|_| LtError::msg("path contains NUL")))
        .collect::<Result<_, _>>()?;
    let ptrs: Vec<*const c_char> = c_paths.iter().map(|p| p.as_ptr()).collect();
    let mut out_data: *mut c_uchar = std::ptr::null_mut();
    let mut out_len: usize = 0;
    let (rc, msg) = with_errbuf(|err, len| unsafe {
        lt_create_torrent_from_files(
            ptrs.as_ptr(),
            ptrs.len(),
            base.as_ptr(),
            piece_size as c_uint,
            &mut out_data,
            &mut out_len,
            err,
            len,
        )
    });
    if rc != 0 {
        return Err(LtError::msg(if msg.is_empty() {
            "failed to create torrent"
        } else {
            &msg
        }));
    }
    Ok(take_buffer(out_data, out_len))
}

fn take_buffer(data: *mut c_uchar, len: usize) -> Vec<u8> {
    if data.is_null() || len == 0 {
        return Vec::new();
    }
    let bytes = unsafe { std::slice::from_raw_parts(data, len) }.to_vec();
    unsafe { lt_free(data as *mut std::ffi::c_void) };
    bytes
}

fn torrent_hex(
    call: impl FnOnce(*mut c_char, usize, *mut c_char, usize) -> c_int,
) -> Result<String, LtError> {
    let mut buf = [0 as c_char; 128];
    let mut errbuf = [0 as c_char; 512];
    let rc = call(buf.as_mut_ptr(), buf.len(), errbuf.as_mut_ptr(), errbuf.len());
    if rc != 0 {
        return Err(err_from_buf(&errbuf, "torrent metadata query failed"));
    }
    Ok(unsafe { CStr::from_ptr(buf.as_ptr()) }
        .to_string_lossy()
        .into_owned())
}

/// v1 info-hash of bencoded `.torrent` bytes, as 40 lowercase hex chars.
pub fn torrent_info_hash_hex(bytes: &[u8]) -> Result<String, LtError> {
    torrent_hex(|buf, buflen, errbuf, errlen| unsafe {
        lt_torrent_info_hash_hex(bytes.as_ptr(), bytes.len(), buf, buflen, errbuf, errlen)
    })
}

/// SHA-256 of the bencoded info dictionary, as 64 lowercase hex chars.
pub fn torrent_fingerprint_hex(bytes: &[u8]) -> Result<String, LtError> {
    torrent_hex(|buf, buflen, errbuf, errlen| unsafe {
        lt_torrent_fingerprint_hex(bytes.as_ptr(), bytes.len(), buf, buflen, errbuf, errlen)
    })
}

/// SHA-256 of a file, as 64 lowercase hex chars.
pub fn sha256_file_hex(path: &Path) -> Result<String, LtError> {
    let c_path = path_cstring(path)?;
    torrent_hex(|buf, buflen, errbuf, errlen| unsafe {
        lt_sha256_file_hex(c_path.as_ptr(), buf, buflen, errbuf, errlen)
    })
}

/// Piece count, piece length and total size of bencoded `.torrent` bytes.
pub fn torrent_shape(bytes: &[u8]) -> Result<(usize, u64, u64), LtError> {
    let mut num_pieces: c_int = 0;
    let mut piece_length: c_int = 0;
    let mut total_size: i64 = 0;
    let mut errbuf = [0 as c_char; 512];
    let rc = unsafe {
        lt_torrent_shape(
            bytes.as_ptr(),
            bytes.len(),
            &mut num_pieces,
            &mut piece_length,
            &mut total_size,
            errbuf.as_mut_ptr(),
            errbuf.len(),
        )
    };
    if rc != 0 {
        return Err(err_from_buf(&errbuf, "torrent metadata query failed"));
    }
    Ok((
        num_pieces.max(0) as usize,
        piece_length.max(0) as u64,
        total_size.max(0) as u64,
    ))
}

/// Expected SHA-1 piece hashes of bencoded `.torrent` bytes (40 lowercase hex
/// chars each, in piece order).
pub fn torrent_piece_hashes_hex(bytes: &[u8]) -> Result<Vec<String>, LtError> {
    let (n, _, _) = torrent_shape(bytes)?;
    let mut buf = vec![0 as c_char; n * 41 + 1];
    let mut errbuf = [0 as c_char; 512];
    let rc = unsafe {
        lt_torrent_piece_hashes_hex(
            bytes.as_ptr(),
            bytes.len(),
            buf.as_mut_ptr(),
            buf.len(),
            errbuf.as_mut_ptr(),
            errbuf.len(),
        )
    };
    if rc != 0 {
        return Err(err_from_buf(
            &errbuf,
            "torrent piece hashes query failed",
        ));
    }
    let text = unsafe { CStr::from_ptr(buf.as_ptr()) }
        .to_string_lossy()
        .into_owned();
    Ok(parse_piece_hashes(&text))
}

/// SHA-1 digest of `bytes` as 40 lowercase hex characters.
pub fn sha1_hex(bytes: &[u8]) -> Result<String, LtError> {
    let mut buf = [0 as c_char; 41];
    let mut errbuf = [0 as c_char; 512];
    let rc = unsafe {
        lt_sha1_hex(
            bytes.as_ptr(),
            bytes.len(),
            buf.as_mut_ptr(),
            buf.len(),
            errbuf.as_mut_ptr(),
            errbuf.len(),
        )
    };
    if rc != 0 {
        return Err(err_from_buf(&errbuf, "sha1 failed"));
    }
    Ok(unsafe { CStr::from_ptr(buf.as_ptr()) }
        .to_string_lossy()
        .into_owned())
}

pub(super) fn parse_piece_hashes(text: &str) -> Vec<String> {
    text.lines().map(str::to_string).collect()
}

fn err_from_buf(errbuf: &[c_char], default: &str) -> LtError {
    let msg = unsafe { CStr::from_ptr(errbuf.as_ptr()) }
        .to_string_lossy()
        .into_owned();
    LtError::msg(if msg.is_empty() {
        default.to_string()
    } else {
        msg
    })
}

/// Create a single-file `.torrent` for `archive`. `piece_size == 0` lets
/// libtorrent choose a piece size automatically.
pub fn create_torrent(archive: &Path, piece_size: u32) -> Result<Vec<u8>, LtError> {
    let path = path_cstring(archive)?;
    let mut out_data: *mut c_uchar = std::ptr::null_mut();
    let mut out_len: usize = 0;
    let (rc, msg) = with_errbuf(|err, len| unsafe {
        lt_create_torrent(
            path.as_ptr(),
            piece_size as c_uint,
            &mut out_data,
            &mut out_len,
            err,
            len,
        )
    });
    if rc != 0 {
        return Err(LtError::msg(if msg.is_empty() {
            "failed to create torrent"
        } else {
            &msg
        }));
    }
    Ok(take_buffer(out_data, out_len))
}
