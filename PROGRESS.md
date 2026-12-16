# GameUP PROGRESS

Updated: 2026-12-16

## Done

- [x] Baseline CLI implementation (Steps 1–4): ZIP tail/Central Directory parser
  with ZIP64 and `store`/`deflate`/`zstd` extraction, CRC32+size diff engine,
  pure byte-ranges-to-pieces mapper, lazy piece-selecting `TorrentReader` over
  libtorrent, atomic verified extraction, loopback seeder.
- [x] 7z/RAR clean full-reinstall fallback via external `7z` (no UnRAR library
  linked/bundled), staging directory swap, prefix filtering, change listing.
- [x] `install` command with `--force` non-empty-directory protection.
- [x] Disk-space display in plans (currently sums changed uncompressed bytes;
  correction specified in T1), archive/change sizes, torrent savings reporting.
- [x] Torrent `--force-reinstall`, filename-based ZIP detection avoiding extra
  piece 0 fetch, no look-ahead piece selection, `thiserror` in `lt.rs`.
- [x] Integration tests: 16 unit + 5 integration green, including real RAR
  fixture with system `rar` 7.30; release binary builds.
- [x] Real-data verification: `plan` on
  `/home/dill/Завантажене/Crime-Simulator-AnkerGames.zip` vs
  `/mnt/HDD500GB/Crime Simulator` (`--prefix "Crime Simulator/"`) reported 31
  modified, 260 unchanged, 0 new, 313 archive entries; read-only.
- [x] Git commits through `8d6dd88` on `master` (not pushed).
- [x] New-phase docs authored with `writing-for-agents`: `SPEC.md`, `PLAN.md`,
  `PROGRESS.md`, and `AGENTS.md` workflow/architecture rules.
- [x] T1 (C5) — net/peak disk accounting, default low-space block, and confirmed
  non-atomic low-space mode.
- [x] T2 (C4) — deletion warning/list, explicit confirmation, keep-selection for
  ZIP/reinstall, traversal protection, and optional `.gameup-manifest` mode.
- [x] T3 (C9/C11) — general target-folder terminology and automatic single-root
  archive prefix resolution for ZIP and 7z/RAR listings; explicit prefix wins,
  while root-level and multi-root layouts keep no prefix. Verified with non-game
  apply tests and a real 7z auto-prefix reinstall test.
- [x] T4 (C10/C6-C7 foundation) — public UI-agnostic plan/progress/result events,
  JSON settings round-trip, temporary guards, persistent deferred cleanup registry,
  and the `cleanup` action.
- [x] T5 slice — UI-independent TUI state/model layer (`src/tui/model.rs`) with
  headless transition tests (`tests/tui_model.rs`): menu, source/target/prefix
  forms, options (force reinstall, manifest, orphan deletion, low-space risk
  confirmation, DHT/LSD/peers), plan review with deletion keep-selection,
  confirmations (low-space, install replace, deletion, cleanup), completion
  prompt, working/result/cleanup/help/error screens; shared `format` module
  for human-readable sizes. Review fixes applied (install-replace path shows
  progress, PageUp/PageDown scroll equivalents, Ctrl/Alt keys never leak into
  text inputs).

## Agreed decisions

- [x] C4 deletion policy: default warning + exact list of local files absent
  from the new archive, then delete all after confirmation; user can choose
  files to keep; manifest optional extra mode, not default.
- [x] C5 disk-space policy: default A (atomic, show net permanent change and
  temporary peak, block below peak); optional C with explicit risk warning for
  low free space (replace in place, non-atomic).
- [x] Optional features accepted: auto-prefix, `verify`, resume, transfer
  limits, profiles/library, multi-volume archives, `doctor`/logs, SHA-256
  verification; rollback history and include/exclude filters are optional-only
  with warnings/disk-cost display.
- [x] Lightweight default resource behavior: no rollback copies/persistent
  caches/large logs unless explicitly enabled; temp/work data cleaned after
  success; optional completion prompt to clean caches now or defer until user
  checks the game and clean later.
- [x] Interface priority: TUI primary, then GUI, then plain CLI; all call the
  shared library core directly (no UI shells out to CLI scripts).
- [x] P2P transport: option A — reuse BitTorrent engine with simple share code
  (name, magnet/info-hash, sender IP:port, SHA-256) over direct ZeroTier/LAN
  peers; DHT/public tracker optional for internet. Folder sharing with
  default-all-selected file/folder exclusions added to C8/T7.
- [x] Folder-sharing implementation mode: option A — share the selected folder
  directly as one multi-file torrent (no temporary snapshot/delta archive);
  excluded entries omitted from the torrent; receiver computes local piece
  hashes against the metadata layout and downloads only differing pieces;
  deletion list comes from the torrent file list.
- [x] TUI stack and input: `ratatui` + `crossterm` with UI-independent
  state/model layer for headless tests; keyboard-primary with mouse support
  (clicks, selections, scrolling) and keyboard equivalents for every mouse
  action.
- [x] GUI stack: `egui`/`eframe` native Rust over the shared state/model layer
  (no webview/Node), mouse and keyboard input, headless model/state tests.

## In progress

- [ ] T5 (C6) — TUI primary interface over the T4 core surface. Model layer
  and headless tests are committed (`92bc37f`); the working tree holds the
  red slice-6 mouse tests. Full state, decisions, and the remaining slice
  plan (mouse regions, view + event loop + bare `gameup` entry, pty tests,
  manual checklist) are written up in [`HANDOFF.md`](HANDOFF.md) for the
  next agent.

## Next

1. Finish T5: mouse layout, view + event loop, CLI entry, pty tests, checklist.
2. T6 follows T4 independently; optional features follow `PLAN.md` dependencies.

## Blocked / Open questions

- None; P0.1 complete. Remaining work follows `PLAN.md` dependencies.
