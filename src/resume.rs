//! Persistent resume data for interrupted torrent updates (SPEC C13).
//!
//! Downloaded pieces live in a stable per-source directory under the cache
//! directory, keyed by the torrent's v1 info-hash. A small sibling state file
//! records the identity and piece layout before any content is transferred;
//! libtorrent's sparse archive file holds the pieces actually downloaded. A
//! successful update removes the data directory and state file, and an
//! explicit discard removes them without completing the update. Keeping the
//! state file outside the data directory avoids colliding with any torrent
//! file name (including archives literally named `state.json`).

use crate::lt;
use crate::torrent::TorrentSourceSpec;
use serde::{Deserialize, Serialize};
use std::fs;
use std::io::{self, ErrorKind};
use std::path::{Component, Path, PathBuf};

/// Suffix of the JSON state file stored as a sibling of the data directory.
pub const STATE_FILE_SUFFIX: &str = ".state.json";
/// Current resume state format version.
pub const RESUME_VERSION: u32 = 1;

#[derive(Debug, thiserror::Error)]
pub enum ResumeError {
    #[error("I/O error: {0}")]
    Io(#[from] io::Error),
    #[error("invalid resume state: {0}")]
    Json(#[from] serde_json::Error),
    #[error("invalid resume key '{0}'")]
    InvalidKey(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResumeState {
    pub version: u32,
    /// Lowercase hex v1 info-hash; also the directory name.
    pub info_hash: String,
    /// Torrent name (for display).
    pub name: String,
    /// Single archive file name inside the resume directory.
    pub file_name: String,
    pub piece_length: u64,
    pub num_pieces: usize,
    pub total_size: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResumeInfo {
    pub state: ResumeState,
    /// Disk space actually occupied by the partial archive file.
    pub allocated_bytes: u64,
}

/// Default resume storage root: `<cache>/gameup/resume`.
pub fn default_root() -> PathBuf {
    crate::lifecycle::cache_dir().join("resume")
}

/// Stable key for a torrent source: its v1 info-hash when available.
pub fn source_key(spec: &TorrentSourceSpec) -> String {
    match spec {
        TorrentSourceSpec::Bytes(bytes) => lt::torrent_info_hash_hex(bytes)
            .ok()
            .filter(|key| valid_key(key))
            .or_else(|| lt::sha1_hex(bytes).ok())
            .unwrap_or_default(),
        TorrentSourceSpec::Magnet(uri) => magnet_info_hash(uri)
            .or_else(|| lt::sha1_hex(uri.as_bytes()).ok())
            .unwrap_or_default(),
    }
}

/// Lowercase hex v1 info-hash parsed from a magnet URI's `xt=urn:btih:`.
pub fn magnet_info_hash(uri: &str) -> Option<String> {
    let query = uri.strip_prefix("magnet:?")?;
    for pair in query.split('&') {
        let Some((key, value)) = pair.split_once('=') else {
            continue;
        };
        if !key.eq_ignore_ascii_case("xt") {
            continue;
        }
        let prefix_len = "urn:btih:".len();
        if value.len() < prefix_len || !value[..prefix_len].eq_ignore_ascii_case("urn:btih:") {
            continue;
        }
        let hash = &value[prefix_len..];
        if hash.len() == 40 && hash.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Some(hash.to_ascii_lowercase());
        }
        if hash.len() == 32 {
            let bytes = decode_base32(hash)?;
            return Some(bytes_to_hex(&bytes));
        }
    }
    None
}

fn decode_base32(text: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(20);
    let mut buf: u32 = 0;
    let mut bits: u32 = 0;
    for ch in text.chars() {
        let value = match ch.to_ascii_uppercase() {
            'A'..='Z' => ch.to_ascii_uppercase() as u32 - 'A' as u32,
            '2'..='7' => 26 + (ch as u32 - '2' as u32),
            _ => return None,
        };
        buf = (buf << 5) | value;
        bits += 5;
        if bits >= 8 {
            bits -= 8;
            out.push((buf >> bits) as u8);
            buf &= (1u32 << bits) - 1;
        }
    }
    (bits == 0 && out.len() == 20).then_some(out)
}

fn bytes_to_hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(DIGITS[(b >> 4) as usize] as char);
        out.push(DIGITS[(b & 0x0f) as usize] as char);
    }
    out
}

pub fn valid_key(key: &str) -> bool {
    key.len() == 40 && key.bytes().all(|b| b.is_ascii_hexdigit())
}

fn is_safe_file_name(name: &str) -> bool {
    if name.is_empty() || name.contains('/') || name.contains('\\') {
        return false;
    }
    let mut components = Path::new(name).components();
    matches!(components.next(), Some(Component::Normal(_))) && components.next().is_none()
}

/// Path of the resume data directory for `key` under `root`.
pub fn entry_dir(root: &Path, key: &str) -> Result<PathBuf, ResumeError> {
    if !valid_key(key) {
        return Err(ResumeError::InvalidKey(key.to_string()));
    }
    Ok(root.join(key))
}

/// Path of the JSON state file for `key`, next to its data directory.
pub fn state_path(root: &Path, key: &str) -> Result<PathBuf, ResumeError> {
    let _ = entry_dir(root, key)?;
    Ok(root.join(format!("{key}{STATE_FILE_SUFFIX}")))
}

/// Look up valid resume data for `key`. Missing, empty, or corrupt data is
/// reported as `Ok(None)` so callers can start fresh instead of trusting it.
pub fn lookup(root: &Path, key: &str) -> Result<Option<ResumeInfo>, ResumeError> {
    let dir = entry_dir(root, key)?;
    let state_path = state_path(root, key)?;
    let data = match fs::read(&state_path) {
        Ok(data) => data,
        Err(err) if err.kind() == ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(ResumeError::Io(err)),
    };
    let state: ResumeState = match serde_json::from_slice(&data) {
        Ok(state) => state,
        Err(_) => return Ok(None),
    };
    if state.version != RESUME_VERSION
        || state.info_hash != key
        || !is_safe_file_name(&state.file_name)
        || state.piece_length == 0
        || state.num_pieces == 0
        || state.total_size == 0
    {
        return Ok(None);
    }
    let data_path = dir.join(&state.file_name);
    let meta = match fs::symlink_metadata(&data_path) {
        Ok(meta) => meta,
        Err(err) if err.kind() == ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(ResumeError::Io(err)),
    };
    if !meta.is_file() || meta.file_type().is_symlink() {
        return Ok(None);
    }
    let allocated_bytes = allocated_bytes(&data_path)?;
    if allocated_bytes == 0 {
        return Ok(None);
    }
    Ok(Some(ResumeInfo {
        state,
        allocated_bytes,
    }))
}

/// Look up resume data for a torrent/archive source.
pub fn lookup_source(
    root: &Path,
    spec: &TorrentSourceSpec,
) -> Result<Option<ResumeInfo>, ResumeError> {
    lookup(root, &source_key(spec))
}

/// Atomically write the JSON state file for `key` under `root`.
pub fn write_state(root: &Path, key: &str, state: &ResumeState) -> Result<(), ResumeError> {
    fs::create_dir_all(root)?;
    let target = state_path(root, key)?;
    let json = serde_json::to_vec_pretty(state)?;
    let tmp = root.join(format!(".{key}{STATE_FILE_SUFFIX}.{}.tmp", std::process::id()));
    let result = (|| -> io::Result<()> {
        fs::write(&tmp, &json)?;
        if let Ok(file) = fs::File::open(&tmp) {
            let _ = file.sync_all();
        }
        fs::rename(&tmp, &target)?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result.map_err(ResumeError::Io)
}

/// Remove the resume data directory and state file for `key`; missing paths
/// are not an error.
pub fn discard(root: &Path, key: &str) -> Result<(), ResumeError> {
    let dir = entry_dir(root, key)?;
    let state = state_path(root, key)?;
    remove_path(&dir).map_err(ResumeError::Io)?;
    remove_path(&state).map_err(ResumeError::Io)
}

/// Remove a declared resume path (file or directory) recursively.
fn remove_path(path: &Path) -> io::Result<()> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.is_dir() && !meta.file_type().is_symlink() => {
            fs::remove_dir_all(path)?;
            Ok(())
        }
        Ok(_) => {
            fs::remove_file(path)?;
            Ok(())
        }
        Err(err) if err.kind() == ErrorKind::NotFound => Ok(()),
        Err(err) => Err(err),
    }
}

fn allocated_bytes(path: &Path) -> io::Result<u64> {
    let meta = fs::symlink_metadata(path)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        Ok(meta.blocks().saturating_mul(512))
    }
    #[cfg(not(unix))]
    {
        Ok(meta.len())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn magnet_info_hash_accepts_hex_and_base32() {
        let hex = "0123456789abcdef0123456789abcdef01234567";
        let uri = format!("magnet:?xt=urn:btih:{hex}&dn=Demo&x.pe=127.0.0.1:6881");
        assert_eq!(magnet_info_hash(&uri).as_deref(), Some(hex));

        // Base32 of the same 20 bytes (RFC 4648, no padding).
        let bytes: Vec<u8> = (0u8..20).collect();
        let mut encoded = String::new();
        let alphabet = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";
        let mut buf: u32 = 0;
        let mut bits = 0u32;
        for b in bytes {
            buf = (buf << 8) | b as u32;
            bits += 8;
            while bits >= 5 {
                bits -= 5;
                encoded.push(alphabet[((buf >> bits) & 31) as usize] as char);
            }
        }
        let expected = bytes_to_hex(&(0u8..20).collect::<Vec<_>>());
        let uri = format!("magnet:?xt=urn:btih:{encoded}&dn=Demo");
        assert_eq!(magnet_info_hash(&uri).as_deref(), Some(expected.as_str()));
    }

    #[test]
    fn lookup_rejects_traversal_and_unsafe_state_files() {
        let dir = std::env::temp_dir().join(format!(
            "gameup-resume-unit-{}-lookup",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        assert!(matches!(
            lookup(&dir, "../etc"),
            Err(ResumeError::InvalidKey(_))
        ));
        let key = "a".repeat(40);
        let entry = dir.join(&key);
        fs::create_dir_all(&entry).unwrap();
        let state = ResumeState {
            version: RESUME_VERSION,
            info_hash: key.clone(),
            name: "x".into(),
            file_name: "../escape.bin".into(),
            piece_length: 16384,
            num_pieces: 1,
            total_size: 1,
        };
        write_state(&dir, &key, &state).unwrap();
        fs::write(entry.join("escape.bin"), b"x").unwrap();
        assert!(lookup(&dir, &key).unwrap().is_none());

        // A torrent file named state.json cannot collide with the sibling
        // state file; valid resume data must still be found.
        let state = ResumeState {
            file_name: "state.json".into(),
            ..state
        };
        let entry = dir.join(&key);
        fs::write(entry.join("state.json"), b"partial").unwrap();
        write_state(&dir, &key, &state).unwrap();
        assert!(lookup(&dir, &key).unwrap().is_some());
        discard(&dir, &key).unwrap();
        assert!(!entry.exists());
        assert!(!state_path(&dir, &key).unwrap().exists());
        let _ = fs::remove_dir_all(&dir);
    }
}
