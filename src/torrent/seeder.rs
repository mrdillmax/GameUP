//! Local torrent seeder session.

use super::*;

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

    /// Like [`Seeder::start`] with explicit network rate/connection limits.
    pub fn start_with_limits(
        torrent_bytes: Vec<u8>,
        archive_path: &Path,
        listen_port: u16,
        enable_dht: bool,
        limits: NetworkLimits,
    ) -> Result<Self, TorrentError> {
        let save_dir = archive_path
            .parent()
            .unwrap_or_else(|| Path::new("."))
            .to_path_buf();
        Self::start_in_with_limits(
            torrent_bytes,
            &save_dir,
            listen_port,
            enable_dht,
            false,
            limits,
        )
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
        Self::start_in_with_limits(
            torrent_bytes,
            save_dir,
            listen_port,
            enable_dht,
            enable_lsd,
            NetworkLimits::default(),
        )
    }

    /// Like [`Seeder::start_in_with`] with network rate/connection limits.
    pub fn start_in_with_limits(
        torrent_bytes: Vec<u8>,
        save_dir: &Path,
        listen_port: u16,
        enable_dht: bool,
        enable_lsd: bool,
        limits: NetworkLimits,
    ) -> Result<Self, TorrentError> {
        let save_dir = save_dir.to_path_buf();
        let mut session =
            LtSession::new(listen_port, enable_dht, enable_lsd, false, limits)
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
