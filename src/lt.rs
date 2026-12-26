//! Rust FFI bindings for `native/lt_shim.cpp` (libtorrent-rasterbar).

use std::ffi::{CStr, CString};
use std::os::raw::{c_char, c_int, c_uchar, c_uint, c_ushort};
use std::path::Path;

#[derive(Debug, thiserror::Error)]
pub enum LtError {
    #[error("{0}")]
    Message(String),
}

impl LtError {
    fn msg(s: impl Into<String>) -> Self {
        Self::Message(s.into())
    }
}

#[repr(C)]
struct LtStatusRaw {
    state: c_int,
    has_metadata: c_int,
    num_pieces: c_int,
    piece_length: c_int,
    total_size: i64,
    total_wanted: i64,
    total_wanted_done: i64,
    total_payload_download: i64,
    total_payload_upload: i64,
    num_peers: c_int,
    download_rate: c_int,
    error_code: c_int,
    error_msg: [c_char; 256],
}

/// Network limits passed to the libtorrent session. Limits are in bytes per
/// second; `0` keeps libtorrent's default (unlimited rates, default
/// connection limit).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct NetworkLimits {
    pub download_limit: u32,
    pub upload_limit: u32,
    pub max_connections: u32,
}

/// Effective values read back from libtorrent after session creation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NetworkSnapshot {
    pub download_limit: u32,
    pub upload_limit: u32,
    pub max_connections: u32,
    pub listen_port: u16,
}

#[derive(Debug, Clone, Default)]
pub struct LtStatus {
    pub state: i32,
    pub has_metadata: bool,
    pub num_pieces: usize,
    pub piece_length: u64,
    pub total_size: u64,
    pub total_wanted: u64,
    pub total_wanted_done: u64,
    pub total_payload_download: i64,
    pub total_payload_upload: i64,
    pub num_peers: i32,
    pub download_rate: i32,
    pub error_code: i32,
    pub error_msg: String,
}

#[repr(C)]
struct LtEventRaw {
    kind: c_int,
    value: c_int,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LtEvent {
    MetadataReceived,
    PieceFinished(usize),
    TorrentFinished,
    TorrentError(i32),
    FileError(i32),
    Other(i32, i32),
}

#[repr(C)]
struct OpaqueSession {
    _private: [u8; 0],
}

#[allow(dead_code)]
unsafe extern "C" {
    fn lt_session_new(
        listen_port: c_ushort,
        enable_dht: c_int,
        enable_lsd: c_int,
        enable_upnp: c_int,
        download_limit: c_int,
        upload_limit: c_int,
        max_connections: c_int,
        errbuf: *mut c_char,
        errlen: usize,
    ) -> *mut OpaqueSession;
    fn lt_session_free(s: *mut OpaqueSession);
    fn lt_session_get_network(
        s: *mut OpaqueSession,
        out_download_limit: *mut c_int,
        out_upload_limit: *mut c_int,
        out_max_connections: *mut c_int,
        out_listen_port: *mut c_ushort,
        errbuf: *mut c_char,
        errlen: usize,
    ) -> c_int;
    fn lt_session_add_torrent(
        s: *mut OpaqueSession,
        data: *const c_uchar,
        len: usize,
        save_path: *const c_char,
        seed_mode: c_int,
        initial_peers_csv: *const c_char,
        errbuf: *mut c_char,
        errlen: usize,
    ) -> c_int;
    fn lt_session_add_magnet(
        s: *mut OpaqueSession,
        uri: *const c_char,
        save_path: *const c_char,
        initial_peers_csv: *const c_char,
        metadata_only: c_int,
        errbuf: *mut c_char,
        errlen: usize,
    ) -> c_int;
    fn lt_session_is_listening(s: *mut OpaqueSession) -> c_int;
    fn lt_session_is_checked(s: *mut OpaqueSession) -> c_int;
    fn lt_session_tick(s: *mut OpaqueSession);
    fn lt_session_pop_event(s: *mut OpaqueSession, out: *mut LtEventRaw) -> c_int;
    fn lt_session_get_status(s: *mut OpaqueSession, out: *mut LtStatusRaw);
    fn lt_session_set_piece_priorities(
        s: *mut OpaqueSession,
        priorities: *const c_uchar,
        n: usize,
        errbuf: *mut c_char,
        errlen: usize,
    ) -> c_int;
    fn lt_session_have_piece(s: *mut OpaqueSession, piece: c_int) -> c_int;
    fn lt_session_read_piece(
        s: *mut OpaqueSession,
        piece: c_int,
        out: *mut *mut c_uchar,
        out_len: *mut usize,
        errbuf: *mut c_char,
        errlen: usize,
    ) -> c_int;
    fn lt_session_num_files(s: *mut OpaqueSession) -> c_int;
    fn lt_session_file_name(s: *mut OpaqueSession, buf: *mut c_char, buflen: usize) -> c_int;
    fn lt_session_file_path(
        s: *mut OpaqueSession,
        index: c_int,
        buf: *mut c_char,
        buflen: usize,
    ) -> c_int;
    fn lt_session_file_size(s: *mut OpaqueSession, index: c_int) -> i64;
    fn lt_session_piece_hashes_hex(s: *mut OpaqueSession, out: *mut c_char, outlen: usize)
    -> c_int;
    fn lt_session_torrent_name(s: *mut OpaqueSession, buf: *mut c_char, buflen: usize) -> c_int;
    fn lt_session_info_hash_hex(s: *mut OpaqueSession, buf: *mut c_char, buflen: usize) -> c_int;
    fn lt_session_fingerprint_hex(s: *mut OpaqueSession, buf: *mut c_char, buflen: usize) -> c_int;
    fn lt_session_reconnect_peers(s: *mut OpaqueSession);
    fn lt_session_pause(s: *mut OpaqueSession);
    fn lt_session_resume(s: *mut OpaqueSession);
    fn lt_create_torrent(
        file_path: *const c_char,
        piece_size: c_uint,
        out_data: *mut *mut c_uchar,
        out_len: *mut usize,
        errbuf: *mut c_char,
        errlen: usize,
    ) -> c_int;
    fn lt_create_torrent_from_files(
        paths: *const *const c_char,
        count: usize,
        base_dir: *const c_char,
        piece_size: c_uint,
        out_data: *mut *mut c_uchar,
        out_len: *mut usize,
        errbuf: *mut c_char,
        errlen: usize,
    ) -> c_int;
    fn lt_torrent_info_hash_hex(
        data: *const c_uchar,
        len: usize,
        buf: *mut c_char,
        buflen: usize,
        errbuf: *mut c_char,
        errlen: usize,
    ) -> c_int;
    fn lt_torrent_fingerprint_hex(
        data: *const c_uchar,
        len: usize,
        buf: *mut c_char,
        buflen: usize,
        errbuf: *mut c_char,
        errlen: usize,
    ) -> c_int;
    fn lt_torrent_shape(
        data: *const c_uchar,
        len: usize,
        out_num_pieces: *mut c_int,
        out_piece_length: *mut c_int,
        out_total_size: *mut i64,
        errbuf: *mut c_char,
        errlen: usize,
    ) -> c_int;
    fn lt_torrent_piece_hashes_hex(
        data: *const c_uchar,
        len: usize,
        out: *mut c_char,
        outlen: usize,
        errbuf: *mut c_char,
        errlen: usize,
    ) -> c_int;
    fn lt_sha1_hex(
        data: *const c_uchar,
        len: usize,
        buf: *mut c_char,
        buflen: usize,
        errbuf: *mut c_char,
        errlen: usize,
    ) -> c_int;
    fn lt_sha256_file_hex(
        path: *const c_char,
        buf: *mut c_char,
        buflen: usize,
        errbuf: *mut c_char,
        errlen: usize,
    ) -> c_int;
    fn lt_free(p: *mut std::ffi::c_void);
}

fn with_errbuf<T>(f: impl FnOnce(*mut c_char, usize) -> T) -> (T, String) {
    let mut buf = [0 as c_char; 512];
    let r = f(buf.as_mut_ptr(), buf.len());
    let msg = unsafe { CStr::from_ptr(buf.as_ptr()) }
        .to_string_lossy()
        .into_owned();
    (r, msg)
}

fn path_cstring(path: &Path) -> Result<CString, LtError> {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        CString::new(path.as_os_str().as_bytes())
            .map_err(|_| LtError::msg("path contains an interior NUL byte"))
    }
    #[cfg(not(unix))]
    {
        CString::new(path.to_string_lossy().as_bytes())
            .map_err(|_| LtError::msg("path contains an interior NUL byte"))
    }
}

fn join_peers(peers: &[String]) -> CString {
    CString::new(peers.join(",")).unwrap_or_else(|_| CString::new("").unwrap())
}

pub struct LtSession {
    ptr: *mut OpaqueSession,
}

// The underlying libtorrent session is internally thread-safe for the calls we
// make, and we only ever use it from one thread at a time.
unsafe impl Send for LtSession {}

impl LtSession {
    pub fn new(
        listen_port: u16,
        enable_dht: bool,
        enable_lsd: bool,
        enable_upnp: bool,
        limits: NetworkLimits,
    ) -> Result<Self, LtError> {
        let (ptr, msg) = with_errbuf(|err, len| unsafe {
            lt_session_new(
                listen_port,
                enable_dht as c_int,
                enable_lsd as c_int,
                enable_upnp as c_int,
                limits.download_limit.min(i32::MAX as u32) as c_int,
                limits.upload_limit.min(i32::MAX as u32) as c_int,
                limits.max_connections.min(i32::MAX as u32) as c_int,
                err,
                len,
            )
        });
        if ptr.is_null() {
            return Err(LtError::msg(if msg.is_empty() {
                "failed to create libtorrent session"
            } else {
                &msg
            }));
        }
        Ok(Self { ptr })
    }

    pub fn add_torrent_bytes(
        &mut self,
        bytes: &[u8],
        save_path: &Path,
        seed_mode: bool,
        initial_peers: &[String],
    ) -> Result<(), LtError> {
        let save = path_cstring(save_path)?;
        let peers = join_peers(initial_peers);
        let (rc, msg) = with_errbuf(|err, len| unsafe {
            lt_session_add_torrent(
                self.ptr,
                bytes.as_ptr(),
                bytes.len(),
                save.as_ptr(),
                seed_mode as c_int,
                peers.as_ptr(),
                err,
                len,
            )
        });
        if rc != 0 {
            return Err(LtError::msg(if msg.is_empty() {
                "failed to add torrent"
            } else {
                &msg
            }));
        }
        Ok(())
    }

    pub fn add_magnet(
        &mut self,
        uri: &str,
        save_path: &Path,
        initial_peers: &[String],
        metadata_only: bool,
    ) -> Result<(), LtError> {
        let uri = CString::new(uri).map_err(|_| LtError::msg("magnet URI contains NUL"))?;
        let save = path_cstring(save_path)?;
        let peers = join_peers(initial_peers);
        let (rc, msg) = with_errbuf(|err, len| unsafe {
            lt_session_add_magnet(
                self.ptr,
                uri.as_ptr(),
                save.as_ptr(),
                peers.as_ptr(),
                metadata_only as c_int,
                err,
                len,
            )
        });
        if rc != 0 {
            return Err(LtError::msg(if msg.is_empty() {
                "failed to add magnet"
            } else {
                &msg
            }));
        }
        Ok(())
    }

    pub fn is_listening(&self) -> bool {
        unsafe { lt_session_is_listening(self.ptr) != 0 }
    }

    /// Read back the effective network settings from the libtorrent session.
    pub fn configured_network(&mut self) -> Result<NetworkSnapshot, LtError> {
        let mut download: c_int = 0;
        let mut upload: c_int = 0;
        let mut connections: c_int = 0;
        let mut port: c_ushort = 0;
        let (rc, msg) = with_errbuf(|err, len| unsafe {
            lt_session_get_network(
                self.ptr,
                &mut download,
                &mut upload,
                &mut connections,
                &mut port,
                err,
                len,
            )
        });
        if rc != 0 {
            return Err(LtError::msg(if msg.is_empty() {
                "failed to read network settings"
            } else {
                &msg
            }));
        }
        Ok(NetworkSnapshot {
            download_limit: download.max(0) as u32,
            upload_limit: upload.max(0) as u32,
            max_connections: connections.max(0) as u32,
            listen_port: port,
        })
    }

    /// Whether libtorrent has finished the initial file check for the torrent.
    pub fn is_checked(&self) -> bool {
        unsafe { lt_session_is_checked(self.ptr) != 0 }
    }

    pub fn tick(&mut self) {
        unsafe { lt_session_tick(self.ptr) }
    }

    pub fn pop_event(&mut self) -> Option<LtEvent> {
        let mut raw = LtEventRaw { kind: 0, value: 0 };
        let has = unsafe { lt_session_pop_event(self.ptr, &mut raw) };
        if has == 0 {
            return None;
        }
        Some(match raw.kind {
            1 => LtEvent::MetadataReceived,
            2 => LtEvent::PieceFinished(raw.value.max(0) as usize),
            3 => LtEvent::TorrentFinished,
            4 => LtEvent::TorrentError(raw.value),
            5 => LtEvent::FileError(raw.value),
            k => LtEvent::Other(k, raw.value),
        })
    }

    pub fn status(&mut self) -> LtStatus {
        let mut raw = LtStatusRaw {
            state: 0,
            has_metadata: 0,
            num_pieces: 0,
            piece_length: 0,
            total_size: 0,
            total_wanted: 0,
            total_wanted_done: 0,
            total_payload_download: 0,
            total_payload_upload: 0,
            num_peers: 0,
            download_rate: 0,
            error_code: 0,
            error_msg: [0; 256],
        };
        unsafe { lt_session_get_status(self.ptr, &mut raw) };
        let error_msg = unsafe { CStr::from_ptr(raw.error_msg.as_ptr()) }
            .to_string_lossy()
            .into_owned();
        LtStatus {
            state: raw.state,
            has_metadata: raw.has_metadata != 0,
            num_pieces: raw.num_pieces.max(0) as usize,
            piece_length: raw.piece_length.max(0) as u64,
            total_size: raw.total_size.max(0) as u64,
            total_wanted: raw.total_wanted.max(0) as u64,
            total_wanted_done: raw.total_wanted_done.max(0) as u64,
            total_payload_download: raw.total_payload_download,
            total_payload_upload: raw.total_payload_upload,
            num_peers: raw.num_peers,
            download_rate: raw.download_rate,
            error_code: raw.error_code,
            error_msg,
        }
    }

    pub fn set_piece_priorities(&mut self, priorities: &[u8]) -> Result<(), LtError> {
        let (rc, msg) = with_errbuf(|err, len| unsafe {
            lt_session_set_piece_priorities(
                self.ptr,
                priorities.as_ptr(),
                priorities.len(),
                err,
                len,
            )
        });
        if rc != 0 {
            return Err(LtError::msg(if msg.is_empty() {
                "failed to set piece priorities"
            } else {
                &msg
            }));
        }
        Ok(())
    }

    pub fn have_piece(&mut self, piece: usize) -> bool {
        unsafe { lt_session_have_piece(self.ptr, piece as c_int) != 0 }
    }

    pub fn read_piece(&mut self, piece: usize) -> Result<Vec<u8>, LtError> {
        let mut ptr: *mut c_uchar = std::ptr::null_mut();
        let mut len: usize = 0;
        let (rc, msg) = with_errbuf(|err, errlen| unsafe {
            lt_session_read_piece(self.ptr, piece as c_int, &mut ptr, &mut len, err, errlen)
        });
        if rc != 0 {
            return Err(LtError::msg(if msg.is_empty() {
                "failed to read piece"
            } else {
                &msg
            }));
        }
        let out = if ptr.is_null() || len == 0 {
            Vec::new()
        } else {
            let v = unsafe { std::slice::from_raw_parts(ptr, len) }.to_vec();
            unsafe { lt_free(ptr as *mut std::ffi::c_void) };
            v
        };
        Ok(out)
    }

    pub fn num_files(&mut self) -> Option<usize> {
        let n = unsafe { lt_session_num_files(self.ptr) };
        if n < 0 { None } else { Some(n as usize) }
    }

    pub fn file_name(&mut self) -> Option<String> {
        let mut buf = [0 as c_char; 4096];
        let n = unsafe { lt_session_file_name(self.ptr, buf.as_mut_ptr(), buf.len()) };
        if n < 0 {
            return None;
        }
        Some(
            unsafe { CStr::from_ptr(buf.as_ptr()) }
                .to_string_lossy()
                .into_owned(),
        )
    }

    /// Path of file `index` in the torrent layout (includes the torrent root
    /// directory for multi-file torrents).
    pub fn file_path(&mut self, index: usize) -> Option<String> {
        let mut buf = [0 as c_char; 4096];
        let n =
            unsafe { lt_session_file_path(self.ptr, index as c_int, buf.as_mut_ptr(), buf.len()) };
        if n < 0 {
            return None;
        }
        Some(
            unsafe { CStr::from_ptr(buf.as_ptr()) }
                .to_string_lossy()
                .into_owned(),
        )
    }

    pub fn file_size(&mut self, index: usize) -> Option<u64> {
        let n = unsafe { lt_session_file_size(self.ptr, index as c_int) };
        if n < 0 { None } else { Some(n as u64) }
    }

    fn session_hex(&mut self, len: usize, call: impl FnOnce(*mut c_char, usize) -> c_int) -> Option<String> {
        let mut buf = vec![0 as c_char; len + 1];
        let rc = call(buf.as_mut_ptr(), buf.len());
        if rc != 0 {
            return None;
        }
        Some(
            unsafe { CStr::from_ptr(buf.as_ptr()) }
                .to_string_lossy()
                .into_owned(),
        )
    }

    /// Expected SHA-1 hashes of all pieces, in order (40 lowercase hex chars
    /// each).
    pub fn piece_hashes_hex(&mut self) -> Option<Vec<String>> {
        let (n, _, _) = self.torrent_shape()?;
        let mut buf = vec![0 as c_char; n * 41 + 1];
        let rc = unsafe { lt_session_piece_hashes_hex(self.ptr, buf.as_mut_ptr(), buf.len()) };
        if rc != 0 {
            return None;
        }
        let text = unsafe { CStr::from_ptr(buf.as_ptr()) }
            .to_string_lossy()
            .into_owned();
        Some(parse_piece_hashes(&text))
    }

    pub fn torrent_name(&mut self) -> Option<String> {
        let mut buf = [0 as c_char; 4096];
        let n = unsafe { lt_session_torrent_name(self.ptr, buf.as_mut_ptr(), buf.len()) };
        if n < 0 {
            return None;
        }
        Some(
            unsafe { CStr::from_ptr(buf.as_ptr()) }
                .to_string_lossy()
                .into_owned(),
        )
    }

    /// Piece count, piece length and total size of the active torrent.
    pub fn torrent_shape(&mut self) -> Option<(usize, u64, u64)> {
        let st = self.status();
        if st.num_pieces == 0 || st.piece_length == 0 {
            return None;
        }
        Some((st.num_pieces, st.piece_length, st.total_size))
    }

    pub fn info_hash_hex(&mut self) -> Option<String> {
        let ptr = self.ptr;
        self.session_hex(40, |buf, len| unsafe {
            lt_session_info_hash_hex(ptr, buf, len)
        })
    }

    pub fn fingerprint_hex(&mut self) -> Option<String> {
        let ptr = self.ptr;
        self.session_hex(64, |buf, len| unsafe {
            lt_session_fingerprint_hex(ptr, buf, len)
        })
    }

    /// Re-issue connections to explicitly configured peers when no peers are
    /// currently connected (used after a selective torrent went "finished"
    /// between reads).
    pub fn reconnect_peers(&mut self) {
        unsafe { lt_session_reconnect_peers(self.ptr) }
    }

    #[allow(dead_code)]
    pub fn pause(&mut self) {
        unsafe { lt_session_pause(self.ptr) }
    }

    #[allow(dead_code)]
    pub fn resume(&mut self) {
        unsafe { lt_session_resume(self.ptr) }
    }
}

impl Drop for LtSession {
    fn drop(&mut self) {
        unsafe { lt_session_free(self.ptr) }
    }
}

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

fn parse_piece_hashes(text: &str) -> Vec<String> {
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

#[cfg(test)]
mod tests {
    use super::sha1_hex;

    #[test]
    fn sha1_known_vectors() {
        let million_a = vec![b'a'; 1_000_000];
        for (input, expected) in [
            (&b""[..], "da39a3ee5e6b4b0d3255bfef95601890afd80709"),
            (&b"abc"[..], "a9993e364706816aba3e25717850c26c9cd0d89d"),
            (
                &b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"[..],
                "84983e441c3bd26ebaae4aa1f95129e5e54670f1",
            ),
            (
                &million_a[..],
                "34aa973cd4c4daa4f61eeb2bdbad27316534016f",
            ),
        ] {
            assert_eq!(
                sha1_hex(input).unwrap(),
                expected,
                "input len {}",
                input.len()
            );
        }
    }
}
