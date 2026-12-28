//! Safe wrapper around a libtorrent session, torrent handles, and piece reads.

use super::tools::parse_piece_hashes;
use super::*;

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
