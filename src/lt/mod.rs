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

mod session;
mod tools;

pub use self::session::LtSession;
pub use self::tools::{
    create_torrent, create_torrent_from_files, sha1_hex, sha256_file_hex,
    torrent_fingerprint_hex, torrent_info_hash_hex, torrent_piece_hashes_hex,
    torrent_shape,
};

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
