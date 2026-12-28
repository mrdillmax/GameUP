//! GameUP library: selective torrent-based updater for local directories and
//! archives.
//!
//! * [`doctor`] — environment diagnostics and opt-in logs (SPEC C19).
//! * [`fingerprint`] — SHA-256 fingerprint computation and verification (SPEC C20).
//! * [`ziparch`] — ZIP tail/Central Directory parser, byte-range mapper,
//!   streaming verified extraction.
//! * [`diff`] — local folder vs archive diff (CRC32) and orphan delete list.
//! * [`pieces`] — byte ranges to torrent piece indices.
//! * [`lt`] / [`torrent`] — libtorrent FFI and a lazily-fetching `Read + Seek`
//!   reader that only requests the pieces that overlap bytes actually read.
//! * [`updater`] — selective update pipeline with progress events (UI-agnostic).
//! * [`reinstall`] — full-reinstall fallback for 7z/RAR (list, diff, clean
//!   extraction) via 7-Zip.
//! * [`settings`] — persisted app/network settings.
//! * [`share`] — P2P folder-share primitives: multi-file torrent creation
//!   with exclusions, copyable share code, and receiver metadata fetch.
//! * [`verify`] — integrity verification and repair (SPEC C12).
//! * [`history`] — optional opt-in rollback history (SPEC C16).
//! * [`profile`] — saved named target/source/options profiles (SPEC C15).
//! * [`lifecycle`] — declared deferred cleanup for work and optional data.
//! * [`flow`] — front-end-agnostic update/install flow: request/outcome
//!   types and the plan/run worker bodies shared by the TUI and the GUI.
//! * [`progress`] — UI-neutral progress state and result summaries shared by
//!   the TUI and the GUI.
//! * [`worker`] — panic-guard for front-end worker threads.
//! * [`gui`] — native desktop front-end state and glue (SPEC C7).

pub mod diff;
pub mod disk;
pub mod doctor;
pub mod filter;
pub mod fingerprint;
pub mod flow;
mod fsutil;
pub mod format;
pub mod gui;
pub mod history;
pub mod lifecycle;
pub mod lt;
pub mod manifest;
pub mod picker;
pub mod pieces;
pub mod profile;
pub mod progress;
pub mod reinstall;
pub mod resume;
pub mod settings;
pub mod share;
pub mod torrent;
pub mod tui;
pub mod updater;
pub mod verify;
pub mod worker;
pub mod ziparch;
