//! BitTorrent piece source backed by libtorrent (through the C ABI shim).
//!
//! [`TorrentReader`] implements `Read + Seek` over the single archive file in a
//! torrent and fetches *only* the pieces that overlap bytes actually read. All
//! other pieces stay unselected (priority 0), which is what lets the updater
//! transfer strictly less than the full archive.

use crate::lt::{LtEvent, LtSession, LtStatus, NetworkLimits};
use crate::resume::{self, ResumeState};
use std::collections::HashMap;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

#[derive(Debug, thiserror::Error)]
pub enum TorrentError {
    #[error("libtorrent backend error: {0}")]
    Backend(String),
    #[error("torrent error: {0}")]
    Torrent(String),
    #[error("download interrupted")]
    Interrupted,
    #[error("timed out after {0:?} waiting for {1}")]
    Timeout(Duration, String),
    #[error(
        "torrent must contain exactly one file (found {0}); put the archive in a single-file torrent"
    )]
    MultiFile(usize),
    #[error("I/O error: {0}")]
    Io(#[from] io::Error),
}

#[derive(Debug, Clone)]
pub enum TorrentSourceSpec {
    /// Raw `.torrent` metainfo bytes.
    Bytes(Vec<u8>),
    /// Magnet URI; metadata is fetched from peers (ut_metadata).
    Magnet(String),
}

#[derive(Debug, Clone)]
pub struct TorrentConfig {
    /// Directory where libtorrent stores downloaded pieces (a sparse file of
    /// the archive's size; only fetched pieces occupy disk space).
    pub save_dir: PathBuf,
    /// Local TCP port to listen on (use [`pick_free_port`] for tests).
    pub listen_port: u16,
    /// Additional peers to connect to, e.g. `["127.0.0.1:9000"]`.
    pub initial_peers: Vec<String>,
    pub enable_dht: bool,
    pub enable_lsd: bool,
    pub enable_upnp: bool,
    /// Download rate limit in bytes per second (`0` = unlimited).
    pub download_limit: u32,
    /// Upload rate limit in bytes per second (`0` = unlimited).
    pub upload_limit: u32,
    /// Maximum peer connections (`0` = libtorrent default).
    pub max_connections: u32,
    /// Timeout for waiting on metadata and on each batch of requested pieces.
    pub timeout: Duration,
    /// Optional persistent resume storage (root directory). When set, the
    /// downloaded sparse archive lives under `<root>/<source-key>` and is kept
    /// if the update is interrupted; callers discard it after success.
    pub resume_root: Option<PathBuf>,
    /// Discard any saved resume data for this source and start fresh.
    pub discard_resume: bool,
    /// Cooperative interruption flag checked while waiting for pieces.
    pub cancel: Option<Arc<AtomicBool>>,
}

impl Default for TorrentConfig {
    fn default() -> Self {
        Self {
            save_dir: std::env::temp_dir().join("gameup-leech"),
            listen_port: 6881,
            initial_peers: Vec::new(),
            enable_dht: true,
            enable_lsd: false,
            enable_upnp: false,
            download_limit: 0,
            upload_limit: 0,
            max_connections: 0,
            timeout: Duration::from_secs(600),
            resume_root: None,
            discard_resume: false,
            cancel: None,
        }
    }
}

/// Pick a currently free TCP port on localhost.
pub fn pick_free_port() -> io::Result<u16> {
    let listener = std::net::TcpListener::bind("127.0.0.1:0")?;
    let port = listener.local_addr()?.port();
    drop(listener);
    Ok(port)
}

/// Create a single-file `.torrent` for `archive`.
/// `piece_size == 0` lets libtorrent choose the piece size automatically.
pub fn create_torrent_bytes(archive: &Path, piece_size: u32) -> Result<Vec<u8>, TorrentError> {
    crate::lt::create_torrent(archive, piece_size).map_err(|e| TorrentError::Backend(e.to_string()))
}

mod fetcher;
mod reader;
mod seeder;

pub use self::fetcher::PieceFetcher;
pub use self::reader::TorrentReader;
pub use self::seeder::Seeder;
