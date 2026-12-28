//! Lazy per-piece selection, waiting, caching, and status reads.

use super::*;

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
    cancel: Option<Arc<AtomicBool>>,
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
            cancel: None,
        }
    }

    pub fn set_cancel(&mut self, cancel: Option<Arc<AtomicBool>>) {
        self.cancel = cancel;
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancel
            .as_ref()
            .is_some_and(|flag| flag.load(Ordering::Relaxed))
    }

    pub(super) fn check_cancel(&self) -> Result<(), TorrentError> {
        if self.is_cancelled() {
            Err(TorrentError::Interrupted)
        } else {
            Ok(())
        }
    }

    pub fn pieces_requested(&self) -> usize {
        self.pieces_requested
    }

    pub fn requested_bytes(&self) -> u64 {
        self.requested_bytes
    }

    pub(super) fn piece_size_at(&self, piece: usize) -> u64 {
        let start = piece as u64 * self.piece_length;
        (self.total_size - start).min(self.piece_length)
    }

    pub(super) fn mark_have(&mut self, piece: usize) {
        if piece < self.num_pieces {
            self.have[piece] = true;
        }
    }

    /// Drain libtorrent alerts, updating the `have` set.
    pub(super) fn pump(&mut self) {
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
    pub(super) fn request_pieces(&mut self, pieces: &[usize]) -> Result<(), TorrentError> {
        self.check_cancel()?;
        let mut newly_requested = false;
        for &p in pieces {
            self.check_cancel()?;
            if p >= self.num_pieces {
                return Err(TorrentError::Torrent(format!(
                    "piece {p} out of range ({})",
                    self.num_pieces
                )));
            }
            if !self.have[p] && !self.requested[p] {
                // After a resumed session libtorrent has already hash-checked
                // the saved pieces. Pieces already present on disk are not
                // requested from the swarm and do not count as transferred.
                if self.session.have_piece(p) {
                    self.mark_have(p);
                    continue;
                }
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

    pub(super) fn wait_for_piece(&mut self, piece: usize) -> Result<(), TorrentError> {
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
            self.check_cancel()?;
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
    pub(super) fn ensure_piece(&mut self, piece: usize) -> Result<(), TorrentError> {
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
            self.check_cancel()?;
            self.wait_for_piece(piece)?;
        }
        Ok(())
    }

    pub(super) fn get_piece(&mut self, piece: usize) -> Result<&[u8], TorrentError> {
        self.check_cancel()?;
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
