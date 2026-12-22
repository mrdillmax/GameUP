//! BitTorrent piece source backed by libtorrent (through the C ABI shim).
//!
//! [`TorrentReader`] implements `Read + Seek` over the single archive file in a
//! torrent and fetches *only* the pieces that overlap bytes actually read. All
//! other pieces stay unselected (priority 0), which is what lets the updater
//! transfer strictly less than the full archive.

use crate::lt::{LtEvent, LtSession, LtStatus};
use std::collections::HashMap;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

#[derive(Debug, thiserror::Error)]
pub enum TorrentError {
    #[error("libtorrent backend error: {0}")]
    Backend(String),
    #[error("torrent error: {0}")]
    Torrent(String),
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
    /// Timeout for waiting on metadata and on each batch of requested pieces.
    pub timeout: Duration,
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
            timeout: Duration::from_secs(600),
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

/// Downloads selected pieces of an open torrent and caches their bytes.
/// Callers only name piece indices; priorities, reconnects, waiting, and
/// storage reads stay in this module.
pub struct PieceFetcher {
    session: LtSession,
    piece_length: u64,
    num_pieces: usize,
    total_size: u64,
    have: Vec<bool>,
    requested: Vec<bool>,
    priorities: Vec<u8>,
    cache: HashMap<usize, Vec<u8>>,
    timeout: Duration,
    pieces_requested: usize,
    requested_bytes: u64,
    error: Option<String>,
}

impl PieceFetcher {
    pub fn new(
        session: LtSession,
        piece_length: u64,
        num_pieces: usize,
        total_size: u64,
        timeout: Duration,
    ) -> Self {
        Self {
            session,
            piece_length,
            num_pieces,
            total_size,
            have: vec![false; num_pieces],
            requested: vec![false; num_pieces],
            priorities: vec![0u8; num_pieces],
            cache: HashMap::new(),
            timeout,
            pieces_requested: 0,
            requested_bytes: 0,
            error: None,
        }
    }

    pub fn pieces_requested(&self) -> usize {
        self.pieces_requested
    }

    pub fn requested_bytes(&self) -> u64 {
        self.requested_bytes
    }

    fn piece_size_at(&self, piece: usize) -> u64 {
        let start = piece as u64 * self.piece_length;
        (self.total_size - start).min(self.piece_length)
    }

    fn mark_have(&mut self, piece: usize) {
        if piece < self.num_pieces {
            self.have[piece] = true;
        }
    }

    /// Drain libtorrent alerts, updating the `have` set.
    fn pump(&mut self) {
        self.session.tick();
        while let Some(ev) = self.session.pop_event() {
            match ev {
                LtEvent::PieceFinished(p) => self.mark_have(p),
                LtEvent::TorrentError(code) | LtEvent::FileError(code) => {
                    let msg = self.session.status().error_msg;
                    self.error = Some(format!(
                        "torrent error{}: {}",
                        if code != 0 {
                            format!(" (code {code})")
                        } else {
                            String::new()
                        },
                        if msg.is_empty() {
                            "unknown error".to_string()
                        } else {
                            msg
                        }
                    ));
                }
                _ => {}
            }
        }
    }

    /// Select exactly `pieces` and leave every other piece at priority 0.
    fn request_pieces(&mut self, pieces: &[usize]) -> Result<(), TorrentError> {
        let mut newly_requested = false;
        for &p in pieces {
            if p >= self.num_pieces {
                return Err(TorrentError::Torrent(format!(
                    "piece {p} out of range ({})",
                    self.num_pieces
                )));
            }
            if !self.requested[p] && !self.have[p] {
                self.requested[p] = true;
                self.pieces_requested += 1;
                self.requested_bytes += self.piece_size_at(p);
                newly_requested = true;
            }
        }
        if newly_requested {
            // Rebuild the full priority vector: only still-missing requested
            // pieces are selected; everything else is explicitly unselected.
            for i in 0..self.num_pieces {
                self.priorities[i] = if self.requested[i] && !self.have[i] {
                    4
                } else {
                    0
                };
            }
            self.session
                .set_piece_priorities(&self.priorities)
                .map_err(|e| TorrentError::Torrent(format!("failed to select pieces: {e}")))?;
        }
        Ok(())
    }

    fn wait_for_piece(&mut self, piece: usize) -> Result<(), TorrentError> {
        if self.have[piece] {
            return Ok(());
        }
        if self.session.have_piece(piece) {
            self.have[piece] = true;
            return Ok(());
        }

        let deadline = Instant::now() + self.timeout;
        let mut last_reconnect = Instant::now();
        loop {
            self.pump();
            if self.have[piece] || self.session.have_piece(piece) {
                self.have[piece] = true;
                return Ok(());
            }
            if let Some(err) = &self.error {
                return Err(TorrentError::Torrent(err.clone()));
            }
            let st = self.session.status();
            if st.error_code != 0 {
                return Err(TorrentError::Torrent(format!(
                    "torrent error: {} (code {})",
                    st.error_msg, st.error_code
                )));
            }
            if st.num_peers == 0 && last_reconnect.elapsed() >= Duration::from_millis(1000) {
                self.session.reconnect_peers();
                last_reconnect = Instant::now();
            }
            if Instant::now() >= deadline {
                return Err(TorrentError::Timeout(
                    self.timeout,
                    format!("piece {piece} (peers: {})", st.num_peers),
                ));
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// Make sure `piece` is downloaded, requesting it if needed.
    fn ensure_piece(&mut self, piece: usize) -> Result<(), TorrentError> {
        self.request_pieces(&[piece])?;
        self.wait_for_piece(piece)
    }

    /// Select and download all `pieces`, leaving all other pieces unselected.
    pub fn download_pieces(&mut self, pieces: &[usize]) -> Result<(), TorrentError> {
        if pieces.is_empty() {
            return Ok(());
        }
        self.request_pieces(pieces)?;
        for &piece in pieces {
            self.wait_for_piece(piece)?;
        }
        Ok(())
    }

    fn get_piece(&mut self, piece: usize) -> Result<&[u8], TorrentError> {
        if !self.cache.contains_key(&piece) {
            self.ensure_piece(piece)?;
            let data = self
                .session
                .read_piece(piece)
                .map_err(|e| TorrentError::Torrent(format!("failed to read piece {piece}: {e}")))?;
            let expected = self.piece_size_at(piece) as usize;
            if data.len() != expected {
                return Err(TorrentError::Torrent(format!(
                    "piece {piece} has {} bytes from storage, expected {expected}",
                    data.len()
                )));
            }
            self.cache.insert(piece, data);
            // Bounded cache: reads are mostly sequential, so drop pieces well
            // behind the current one.
            if self.cache.len() > 16 {
                let cutoff = piece.saturating_sub(8);
                self.cache.retain(|&idx, _| idx >= cutoff);
            }
        }
        Ok(self.cache.get(&piece).expect("piece cached"))
    }

    /// Read one downloaded piece's bytes (requesting and waiting for it if
    /// necessary), verifying its stored length.
    pub fn read_piece(&mut self, piece: usize) -> Result<&[u8], TorrentError> {
        self.get_piece(piece)
    }

    pub fn status(&mut self) -> LtStatus {
        self.session.status()
    }
}

pub struct TorrentReader {
    fetcher: PieceFetcher,
    pub save_dir: PathBuf,
    pub piece_length: u64,
    pub num_pieces: usize,
    pub total_size: u64,
    pub file_name: String,
    pos: u64,
}

impl TorrentReader {
    /// Create the session, add the torrent and wait until metadata (and the
    /// single-file layout) is available. Does not download any content pieces.
    pub fn open(spec: TorrentSourceSpec, config: TorrentConfig) -> Result<Self, TorrentError> {
        std::fs::create_dir_all(&config.save_dir)?;
        let mut session = LtSession::new(
            config.listen_port,
            config.enable_dht,
            config.enable_lsd,
            config.enable_upnp,
        )
        .map_err(|e| TorrentError::Backend(e.to_string()))?;
        match &spec {
            TorrentSourceSpec::Bytes(bytes) => session
                .add_torrent_bytes(bytes, &config.save_dir, false, &config.initial_peers)
                .map_err(|e| TorrentError::Backend(e.to_string()))?,
            TorrentSourceSpec::Magnet(uri) => session
                .add_magnet(uri, &config.save_dir, &config.initial_peers, true)
                .map_err(|e| TorrentError::Backend(e.to_string()))?,
        }

        let deadline = Instant::now() + config.timeout;
        let mut have_events = Vec::new();
        let meta = loop {
            session.tick();
            while let Some(ev) = session.pop_event() {
                if let LtEvent::PieceFinished(p) = ev {
                    have_events.push(p);
                }
            }
            let st = session.status();
            if st.error_code != 0 {
                return Err(TorrentError::Torrent(format!(
                    "{} (code {})",
                    st.error_msg, st.error_code
                )));
            }
            if session.is_checked()
                && st.has_metadata
                && let Some(num_files) = session.num_files()
                && num_files > 0
            {
                break st;
            }
            if Instant::now() >= deadline {
                return Err(TorrentError::Timeout(
                    config.timeout,
                    "torrent metadata".into(),
                ));
            }
            std::thread::sleep(Duration::from_millis(20));
        };

        let num_files = session.num_files().unwrap_or(0);
        if num_files != 1 {
            return Err(TorrentError::MultiFile(num_files));
        }
        let file_name = session.file_name().unwrap_or_default();
        if file_name.is_empty() {
            return Err(TorrentError::Torrent(
                "torrent does not expose a file name".into(),
            ));
        }
        if meta.piece_length == 0 || meta.num_pieces == 0 || meta.total_size == 0 {
            return Err(TorrentError::Torrent(
                "torrent metadata has invalid piece or size information".into(),
            ));
        }

        let mut fetcher = PieceFetcher::new(
            session,
            meta.piece_length,
            meta.num_pieces,
            meta.total_size,
            config.timeout,
        );
        for p in have_events {
            fetcher.mark_have(p);
        }
        Ok(Self {
            fetcher,
            save_dir: config.save_dir,
            piece_length: meta.piece_length,
            num_pieces: meta.num_pieces,
            total_size: meta.total_size,
            file_name,
            pos: 0,
        })
    }

    /// Number of distinct pieces requested from the swarm so far.
    pub fn pieces_requested(&self) -> usize {
        self.fetcher.pieces_requested()
    }

    /// Sum of the on-wire sizes of all requested pieces.
    pub fn requested_bytes(&self) -> u64 {
        self.fetcher.requested_bytes()
    }

    /// Current libtorrent status (downloaded bytes, peers, speed, ...).
    pub fn status(&mut self) -> LtStatus {
        self.fetcher.status()
    }

    /// The sparse archive file libtorrent writes in `save_dir` (if present).
    pub fn stored_archive_path(&self, save_dir: &Path) -> PathBuf {
        save_dir.join(&self.file_name)
    }
}

impl Read for TorrentReader {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if buf.is_empty() || self.pos >= self.total_size {
            return Ok(0);
        }
        let want = (self.total_size - self.pos).min(buf.len() as u64) as usize;
        // Select every piece overlapping the bytes requested by this read up
        // front (e.g. a read crossing a piece boundary), and nothing beyond it.
        let read_pieces = crate::pieces::map_range_to_pieces(
            self.pos..self.pos + want as u64,
            self.piece_length,
            self.num_pieces,
        );
        self.fetcher
            .request_pieces(&read_pieces)
            .map_err(io::Error::other)?;
        let mut done = 0usize;
        while done < want {
            let piece = (self.pos / self.piece_length) as usize;
            let within = (self.pos % self.piece_length) as usize;
            let (copied, advance) = {
                let data = self.fetcher.get_piece(piece).map_err(io::Error::other)?;
                if within >= data.len() {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        format!("read position inside piece {piece} is out of bounds"),
                    ));
                }
                let n = (data.len() - within).min(want - done);
                buf[done..done + n].copy_from_slice(&data[within..within + n]);
                (n, n as u64)
            };
            done += copied;
            self.pos += advance;
        }
        Ok(want)
    }
}

impl Seek for TorrentReader {
    fn seek(&mut self, style: SeekFrom) -> io::Result<u64> {
        let base = match style {
            SeekFrom::Start(n) => {
                self.pos = n;
                return Ok(n);
            }
            SeekFrom::End(d) => self.total_size as i128 + d as i128,
            SeekFrom::Current(d) => self.pos as i128 + d as i128,
        };
        if base < 0 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "seek to negative position",
            ));
        }
        self.pos = base as u64;
        Ok(self.pos)
    }
}

/// A seeding session for a local archive. libtorrent serves peers from its own
/// network thread; call [`Seeder::tick`] periodically to drain alerts/status.
pub struct Seeder {
    session: LtSession,
    pub listen_port: u16,
    pub save_dir: PathBuf,
}

impl Seeder {
    /// Seed `archive_path` using `torrent_bytes` (whose single file name must
    /// match the archive's file name). `seed_mode` skips the initial hash check.
    pub fn start(
        torrent_bytes: Vec<u8>,
        archive_path: &Path,
        listen_port: u16,
        enable_dht: bool,
    ) -> Result<Self, TorrentError> {
        let save_dir = archive_path
            .parent()
            .unwrap_or_else(|| Path::new("."))
            .to_path_buf();
        Self::start_in(torrent_bytes, &save_dir, listen_port, enable_dht)
    }

    /// Seed `torrent_bytes` with libtorrent's `save_path` set to `save_dir`.
    /// For a folder share, `save_dir` is the parent of the shared folder so
    /// the torrent's root directory resolves to that folder.
    pub fn start_in(
        torrent_bytes: Vec<u8>,
        save_dir: &Path,
        listen_port: u16,
        enable_dht: bool,
    ) -> Result<Self, TorrentError> {
        Self::start_in_with(torrent_bytes, save_dir, listen_port, enable_dht, false)
    }

    /// Like [`Seeder::start_in`] with explicit local peer discovery.
    pub fn start_in_with(
        torrent_bytes: Vec<u8>,
        save_dir: &Path,
        listen_port: u16,
        enable_dht: bool,
        enable_lsd: bool,
    ) -> Result<Self, TorrentError> {
        let save_dir = save_dir.to_path_buf();
        let mut session = LtSession::new(listen_port, enable_dht, enable_lsd, false)
            .map_err(|e| TorrentError::Backend(e.to_string()))?;
        session
            .add_torrent_bytes(&torrent_bytes, &save_dir, true, &[])
            .map_err(|e| TorrentError::Backend(e.to_string()))?;
        // Wait until the listen socket is actually bound so peers connecting
        // immediately after `start()` don't race against session startup.
        let deadline = Instant::now() + Duration::from_secs(10);
        while !(session.is_listening() && session.is_checked()) {
            session.tick();
            if Instant::now() >= deadline {
                return Err(TorrentError::Backend(
                    "seeder did not become ready in time".into(),
                ));
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        Ok(Self {
            session,
            listen_port,
            save_dir,
        })
    }

    pub fn tick(&mut self) {
        self.session.tick();
    }

    pub fn drain_events(&mut self) -> Vec<LtEvent> {
        let mut out = Vec::new();
        while let Some(ev) = self.session.pop_event() {
            out.push(ev);
        }
        out
    }

    pub fn status(&mut self) -> LtStatus {
        self.session.status()
    }
}
