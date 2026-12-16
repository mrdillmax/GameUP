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
        errbuf: *mut c_char,
        errlen: usize,
    ) -> *mut OpaqueSession;
    fn lt_session_free(s: *mut OpaqueSession);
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
    ) -> Result<Self, LtError> {
        let (ptr, msg) = with_errbuf(|err, len| unsafe {
            lt_session_new(
                listen_port,
                enable_dht as c_int,
                enable_lsd as c_int,
                enable_upnp as c_int,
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
    let bytes = if out_data.is_null() || out_len == 0 {
        Vec::new()
    } else {
        unsafe { std::slice::from_raw_parts(out_data, out_len) }.to_vec()
    };
    if !out_data.is_null() {
        unsafe { lt_free(out_data as *mut std::ffi::c_void) };
    }
    Ok(bytes)
}
