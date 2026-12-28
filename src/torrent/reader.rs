//! `Read + Seek` torrent source, resume setup, and single-file metadata checks.

use super::*;

pub struct TorrentReader {
    fetcher: PieceFetcher,
    pub save_dir: PathBuf,
    pub piece_length: u64,
    pub num_pieces: usize,
    pub total_size: u64,
    pub file_name: String,
    pos: u64,
    /// Resume storage (root, key) owned by this session, removed by callers
    /// after a successful update or explicit discard.
    resume: Option<(PathBuf, String)>,
}

/// Removes a freshly created resume data directory and state file if opening
/// fails before the state is committed; disarmed once the state is written or
/// reused.
struct NewResumeDirGuard(Option<(PathBuf, String)>);

impl Drop for NewResumeDirGuard {
    fn drop(&mut self) {
        if let Some((root, key)) = self.0.take() {
            let _ = resume::discard(&root, &key);
        }
    }
}

fn io_from_torrent(err: TorrentError) -> io::Error {
    // Do not use ErrorKind::Interrupted: std readers retry on it, which would
    // spin forever on a cancelled download. Callers map cancellation from the
    // shared flag and the TorrentError value.
    io::Error::other(err)
}

fn cancel_requested(cancel: Option<&Arc<AtomicBool>>) -> bool {
    cancel.is_some_and(|flag| flag.load(Ordering::Relaxed))
}

impl TorrentReader {
    /// Create the session, add the torrent and wait until metadata (and the
    /// single-file layout) is available. Does not download any content pieces.
    ///
    /// With [`TorrentConfig::resume_root`] set, the sparse archive lives in a
    /// stable per-info-hash resume directory so an interrupted transfer can be
    /// continued on the next run.
    pub fn open(spec: TorrentSourceSpec, config: TorrentConfig) -> Result<Self, TorrentError> {
        std::fs::create_dir_all(&config.save_dir)?;
        let resume_key = config.resume_root.as_ref().map(|_| resume::source_key(&spec));
        let mut new_dir: Option<(PathBuf, String)> = None;
        let save_dir = if let Some(root) = &config.resume_root {
            let key = resume_key.as_deref().unwrap_or_default();
            let dir = resume::entry_dir(root, key)
                .map_err(|e| TorrentError::Torrent(format!("invalid resume key: {e}")))?;
            if config.discard_resume {
                resume::discard(root, key).map_err(|e| {
                    TorrentError::Torrent(format!("cannot discard saved resume data: {e}"))
                })?;
            } else {
                let reusable = match resume::lookup(root, key) {
                    Ok(info) => info.is_some(),
                    Err(err) => {
                        return Err(TorrentError::Torrent(format!(
                            "cannot read saved resume data: {err}"
                        )));
                    }
                };
                if !reusable {
                    // Remove stale/corrupt/empty artifacts before a fresh start.
                    resume::discard(root, key).map_err(|e| {
                        TorrentError::Torrent(format!("cannot clear stale resume data: {e}"))
                    })?;
                }
            }
            let existed = dir.exists();
            std::fs::create_dir_all(&dir)?;
            if !existed {
                new_dir = Some((root.clone(), key.to_string()));
            }
            dir
        } else {
            config.save_dir.clone()
        };
        let mut new_dir_guard = NewResumeDirGuard(new_dir);

        let mut session = LtSession::new(
            config.listen_port,
            config.enable_dht,
            config.enable_lsd,
            config.enable_upnp,
            NetworkLimits {
                download_limit: config.download_limit,
                upload_limit: config.upload_limit,
                max_connections: config.max_connections,
            },
        )
        .map_err(|e| TorrentError::Backend(e.to_string()))?;
        match &spec {
            TorrentSourceSpec::Bytes(bytes) => session
                .add_torrent_bytes(bytes, &save_dir, false, &config.initial_peers)
                .map_err(|e| TorrentError::Backend(e.to_string()))?,
            TorrentSourceSpec::Magnet(uri) => session
                .add_magnet(uri, &save_dir, &config.initial_peers, true)
                .map_err(|e| TorrentError::Backend(e.to_string()))?,
        }

        let deadline = Instant::now() + config.timeout;
        let mut have_events = Vec::new();
        let meta = loop {
            if cancel_requested(config.cancel.as_ref()) {
                return Err(TorrentError::Interrupted);
            }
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

        let resume = if let (Some(root), Some(key)) = (&config.resume_root, &resume_key) {
            let state = ResumeState {
                version: resume::RESUME_VERSION,
                info_hash: key.clone(),
                name: session.torrent_name().unwrap_or_default(),
                file_name: file_name.clone(),
                piece_length: meta.piece_length,
                num_pieces: meta.num_pieces,
                total_size: meta.total_size,
            };
            match resume::lookup(root, key) {
                Ok(Some(info)) if info.state == state => {}
                Ok(_) => {
                    // Corrupt or stale state is replaced; libtorrent re-checks
                    // the sparse data file and keeps only valid pieces.
                    resume::write_state(root, key, &state).map_err(|e| {
                        TorrentError::Torrent(format!("cannot save resume state: {e}"))
                    })?;
                }
                Err(err) => {
                    return Err(TorrentError::Torrent(format!(
                        "cannot read saved resume state: {err}"
                    )));
                }
            }
            // The directory now holds committed resume state; keep it.
            new_dir_guard.0 = None;
            Some((root.clone(), key.clone()))
        } else {
            None
        };

        let mut fetcher = PieceFetcher::new(
            session,
            meta.piece_length,
            meta.num_pieces,
            meta.total_size,
            config.timeout,
        );
        fetcher.set_cancel(config.cancel.clone());
        for p in have_events {
            fetcher.mark_have(p);
        }
        Ok(Self {
            fetcher,
            save_dir,
            piece_length: meta.piece_length,
            num_pieces: meta.num_pieces,
            total_size: meta.total_size,
            file_name,
            pos: 0,
            resume,
        })
    }

    /// Resume storage root and key owned by this session, if resume is enabled.
    pub fn resume_location(&self) -> Option<(&Path, &str)> {
        self.resume
            .as_ref()
            .map(|(root, key)| (root.as_path(), key.as_str()))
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
        if self.fetcher.is_cancelled() {
            return Err(io::Error::other("torrent download cancelled"));
        }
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
            .map_err(io_from_torrent)?;
        let mut done = 0usize;
        while done < want {
            let piece = (self.pos / self.piece_length) as usize;
            let within = (self.pos % self.piece_length) as usize;
            let (copied, advance) = {
                let data = self.fetcher.get_piece(piece).map_err(io_from_torrent)?;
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
