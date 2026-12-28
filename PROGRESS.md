# GameUP PROGRESS

Updated: 2026-12-28

## Current state

P0.1 and T1–T20 are complete (capabilities C1–C22); the project is
feature-complete.

Implemented areas:

- Selective ZIP updates (ZIP/ZIP64 tail parsing, CRC32+size diff, piece-range
  mapping, lazy libtorrent reads, atomic verified writes) plus 7z/RAR clean
  reinstall fallback through external `7z`, multi-volume checks, auto-prefix
  detection, deletion warning/list/keep-selection, optional manifest, and
  net/peak/low-space disk accounting.
- `install`, `update`, `verify`/`--repair`, `doctor`/logs, SHA-256 fingerprint
  verification, resume for interrupted torrents, transfer/network limits, saved
  profiles/library, optional rollback history, and optional include/exclude
  filters.
- P2P sharing of archives and folders: direct multi-file folder torrents with
  exclusions, share codes with metadata fingerprint validation, selective
  receiver apply, ZeroTier walkthrough.
- TUI (`gameup`, ratatui/crossterm), native GUI (`gameup-gui`, egui/eframe),
  and CLI over one shared core; graphite/warm-amber visual design; shared
  pure-Rust file/folder picker in both UIs.
- Docs: `SPEC.md`, `PLAN.md`, `PROGRESS.md`, `AGENTS.md`, `CODING_STANDARDS.md`,
  `README.md`, `docs/tui-checklist.md`, `docs/gui-checklist.md`,
  `docs/zerotier-walkthrough.md`.

## In progress

- None.

## Next

- T21 (C23): prebuilt Linux and Windows releases via GitHub Actions.
- T22 (C24): end-user README rewrite in English and Ukrainian with visuals.

## Blocked / Open questions

- None.
