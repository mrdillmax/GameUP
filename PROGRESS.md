# GameUP PROGRESS

Updated: 2026-12-15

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

- [x] P0.1 Requirements clarification complete. All decisions recorded in
  `SPEC.md`/`PLAN.md`; `PEC.md` confirmed as typo for `SPEC.md`. No
  implementation code for new tasks had been started before P0.1.

## In progress

- [ ] T1 — accurate disk-space accounting (C5): net permanent change,
  temporary peak, default-mode block below peak, optional low-space mode with
  explicit risk confirmation. Starting tests first.

## Next

1. Complete T1 tests-first, then update docs and commit.
2. Continue independent tasks from `PLAN.md` (T2 deletion warning/keep flow,
   T3 non-game/auto-prefix, etc.) in dependency order.
3. T4 after T1/T2; T5/T6 after T4; optional features per `PLAN.md`.

## Blocked / Open questions

- None; P0.1 complete. Remaining work follows `PLAN.md` dependencies.
