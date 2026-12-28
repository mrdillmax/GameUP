# GameUP SPEC

Status: Complete — P0.1 and capabilities C1–C22 are implemented. Task history
lives in [`PLAN.md`](PLAN.md) and final status in [`PROGRESS.md`](PROGRESS.md).

## Product

GameUP installs and updates a local directory (a game, an application, or any
archive content) from a local archive or from peers over BitTorrent. It prefers
selective ZIP updates that transfer and write only changed entries, reports
accurate sizes and disk impact, preserves user-owned files, and exposes the
same UI-agnostic core through CLI, TUI, and GUI.

The primary audience is games, but no behavior may assume files are games: any
folder/archive pair with an optional `--prefix` works.

## Interface priority

1. **TUI** is the primary interface for normal users.
2. **GUI** is next.
3. **Plain CLI** remains a lightweight front-end for automation and terminals.

All three use the same Rust library core directly and perform the same actions.
No front-end spawns another front-end or shells out to CLI commands; TUI/GUI
bindings call core functions and consume core events in-process.

## Defaults and resource discipline

By default GameUP behaves like a careful manual update: fetch only needed data,
apply changes atomically where safe, and remove temporary work data after
success. No rollback copies, old-version archives, or long-lived caches are
created unless the user explicitly enables the corresponding optional feature.
Optional features expose their disk cost before use.

## Capabilities and completion criteria

### C1 — Selective ZIP update

- Parse only the ZIP tail / Central Directory; map each changed entry's
  compressed byte span to torrent pieces.
- Fetch only pieces overlapping bytes actually read; all other pieces stay
  unselected.
- Detect changes by missing local file, size mismatch, or CRC32 mismatch.
- Write atomically through a sibling `.<name>.gameup.tmp`, verify size + CRC32,
  flush, then rename. On failure remove the temp file and leave the old file
  untouched.
- Reject path traversal and solid archives in the selective path.

Ready when `cargo test` covers ZIP parsing (including ZIP64/store/deflate/zstd),
diffing, piece mapping, atomic failure behavior, and a loopback torrent update
whose payload download is strictly smaller than the archive.

### C2 — 7z/RAR clean full-reinstall fallback

- Detect 7z and RAR, list/diff changes for display, extract the whole archive
  into a sibling staging directory, and replace the old directory only after
  successful extraction.
- RAR extraction delegates to the external `7z` executable; no UnRAR library is
  linked or bundled.
- `--force-reinstall` uses the same clean path for ZIP and for torrents.

Ready when integration tests create real `.7z` and `.rar` fixtures (skipping
green only when `7z`/`rar` is absent), verify change listing, staging cleanup,
old-data replacement, and prefix exclusion.

### C3 — Install and update commands

- `install` sets up a game/application in a new or empty directory; `--force`
  cleanly replaces a non-empty directory after explicit confirmation.
- `update` applies selective ZIP or clean 7z/RAR updates to an existing
  directory.
- Both work from a local archive or a `.torrent`/magnet source.

Ready when CLI tests/tryouts cover install into a missing directory, refusal to
overwrite a non-empty directory without `--force`, forced replacement, and
update for local and torrent sources.

### C4 — Deletion of files missing from the new archive, with user choice

- By default, update finds every local file in the target root that is absent
  from the new archive and presents a warning with the exact list before
  modifying the target directory. The default selection deletes all of those
  files.
- Before deletion, the user can choose which listed files to keep; kept files
  are untouched and reported as kept. Behavior covers local archives, torrents,
  CLI/TUI/GUI, and the clean reinstall fallback (kept files are preserved across
  the staging swap too).
- A manifest is available as an optional extra mode (not required for default
  operation); when enabled it records GameUP-installed files to help identify
  them, while the default warning/selection flow remains unchanged.
- Path traversal entries can never delete outside the target root.

Ready when tests prove: default update emits/produces the deletion warning and
exact list, then deletes every missing local file after confirmation; selecting
a file to keep preserves it and leaves it out of the deletion list; the same
keep selection preserves files across clean reinstall; non-interactive runs
cannot delete without an explicit confirmation/selection path; optional
manifest mode records/updates state correctly without changing the default
behavior; path traversal cannot delete outside the target root.

### C5 — Accurate disk-space reporting

- Default atomic mode (A): report target filesystem free/total space, the
  **net permanent change** in used space (new/changed bytes minus bytes freed by
  removed/replaced files), and the **temporary peak** needed during the update
  (largest replaced file's temp copy plus torrent work data if on the same
  filesystem) as separate numbers. Block/warn before work if free space is
  below the temporary peak.
- Optional low-space/economical mode (C, off by default): the user may choose
  it after an explicit risk warning; old files are removed before writing new
  ones so only roughly the net change is needed, accepting that a crash or
  power loss during the write can corrupt those files.
- Do not present the sum of all changed file sizes as required free space when
  those files replace existing files; plans and results use the same accounting.

Ready when unit tests with synthetic file-size tables verify net delta and
temporary peak; output on a replacement update shows the small net change
rather than the multi-gigabyte sum; default mode blocks below temporary peak;
low-space mode requires explicit risk confirmation, uses the reduced-space
path, and is documented as non-atomic.

### C6 — TUI

- Interactive terminal UI over the same core: choose local archive or torrent,
  target directory, prefix, plan changes with sizes/disk impact, toggle removal
  of version-deleted GameUP files and keep-user-files behavior, confirm, show
  progress, and show the final result.
- Keyboard is the primary input and every action is reachable from the keyboard;
  mouse control is also supported (click buttons/checkboxes/list rows, toggle
  selections, scroll, navigate screens) with keyboard equivalents for every
  mouse action.
- Built with `ratatui` + `crossterm` and a UI-independent state/model layer so
  flows can be tested headlessly.

Ready when state-transition tests run headlessly (no real terminal required),
covering both keyboard and mouse event mappings, keybindings/mouse controls and
confirmation flow are documented, every core operation is reachable without
memorizing CLI flags, and the TUI is exercised against at least one local
archive and one loopback torrent scenario.

### C7 — GUI

- Desktop GUI over the same core with the same plan/options/progress/result
  flows as C6, including disk impact and deletion controls. Built with
  `egui`/`eframe` (native Rust, no webview/Node dependency); mouse and
  keyboard input supported. Shipped as a separate `gameup-gui` binary; the
  bare `gameup` entry stays the TUI.
- The GUI owns its egui state layer (no I/O in it) and reuses the library
  core commands and workers directly; it does not share the TUI model.
  One window: screens are pages within it and confirmations are egui modal
  dialogs over the same window. There is no in-app help screen; egui
  widgets are self-explanatory and the manual checklist doc carries the
  procedure documentation.

Ready when the GUI builds on Linux, its state layer is covered by automated
headless tests (no display required), all C6 flows except the in-app help
screen are reachable through widgets (with keyboard and mouse), and a
documented manual checklist passes against local archive and loopback
torrent sources.

### C8 — Peer-to-peer sharing of updates between people

- A sender can share an archive/update (or an existing folder directly) with
  another person over a reachable network (for example a ZeroTier virtual LAN)
  without a central tracker or manual torrent tooling. Share transport uses the
  BitTorrent engine with a simple share code (name, magnet/info-hash,
  sender IP:port, SHA-256 fingerprint); DHT/public tracker is an explicit
  optional toggle for internet use. The share code is a single copyable
  `gameup://share/1/<base64url>` URI; its payload carries the display name, the
  v1 info-hash (hex), the sender `IP:port`, and the SHA-256 of the torrent's
  bencoded info dictionary. The receiver validates the fingerprint against the
  metadata it obtains before touching the target.
- When sharing a folder, sender chooses the folder and sees a file/folder tree
  with everything selected by default; unchecking files/folders excludes them
  from the shared manifest/data entirely. Excluded entries are never sent or
  considered part of the shared set. The folder is shared directly as one
  multi-file torrent built from the selected files, with no temporary
  snapshot or delta archive.
- Receiver connects using the share code/address, obtains torrent metadata,
  computes local piece hashes over the same file order and piece layout,
  downloads only differing pieces, writes only changed files atomically, and
  handles deletions through the C4 warning/list/keep-selection policy using
  the torrent file list.
- Sharing works for ZIP, 7z, RAR, arbitrary archive content, and shared folders;
  no game-only assumptions.
- Private/VPN networks work by allowing explicit peer addresses/discovery;
  no assumptions about public internet exposure.

Ready when an automated local/loopback two-process test covers sender share
creation, receiver discovery/connection, hash-based comparison, selective
plan/update (including folder sharing with excluded files/folders), and clean
teardown; a documented two-machine ZeroTier walkthrough works with firewall and
address instructions; and the UI exposes the share code/address and status.

### C9 — General non-game content

- The same install/update/selective/fallback flows work for arbitrary
  applications and archives, with `--prefix` optional and no hardcoded game
  layout assumptions.
- Docs and UI avoid implying game-only behavior.

Ready when an integration test installs and updates a non-game archive layout
and the README/UI terminology states support for any folder/archive.

### C10 — Lightweight defaults and deferred cleanup

- Default install/update leaves no rollback copies, old archives, or persistent
  caches; temporary work data is removed after success (and cleaned on failure
  when safe).
- Optional setting: after install/update show a completion prompt ("everything
  installed/updated") asking whether to delete temporary caches/extra files now
  or keep them while the user checks the game works, with a later cleanup action
  that reports what it will remove and frees it. Off/explicit per settings.
- No optional feature (rollback, filters, resume cache, etc.) stores data on disk
  unless enabled, and disabling/cleaning it removes its data.

Ready when tests prove default update removes torrent work/temp data; deferred
cleanup keeps only declared cleanup data, later cleanup deletes it and reports
sizes; completion-prompt setting is optional; optional features create no
artifacts when disabled.

### C11 — Automatic prefix detection

- When the archive has one obvious root folder and no prefix was given, propose
  and apply it automatically (with the detected prefix shown in the plan); for
  multi-root archives keep behavior explicit.

Ready when tests cover single-root archive auto-prefix, multi-root no-prefix
fallback, explicit prefix override, and display in plan output.

### C12 — Integrity verification and repair (`verify`)

- Check the installed target against the archive/recorded data and report
  missing, size-mismatched, or CRC-mismatched files; repair only those files
  through the existing selective/fallback pipeline.

Ready when tests corrupt/delete/alter a file and `verify` detects exactly those
files, repairs only them, and reports a clean target afterwards.

### C13 — Resume interrupted updates

- Persist torrent resume state and downloaded pieces when an update is
  interrupted, and offer to continue from that state on the next run; default
  successful completion removes the resume data.

Ready when a test interrupts after partial piece download, resumes, completes
with correct CRC, and both default cleanup and explicit discard paths remove the
resume artifacts.

### C14 — Transfer limits and network settings

- Configurable download/upload limits, connection limits, and listen port for
  seeding/leeching, exposed in settings and TUI/GUI.

Ready when settings tests assert values reach the libtorrent shim, CLI/config
round-trip preserves them, and a throttled loopback transfer respects limits.

### C15 — Profiles and library

- Remember named target directories, source descriptors (local archive/torrent/
  magnet/peers), prefix, and options; list saved entries and launch plan/update/
  verify for them.

Ready when profile persistence round-trips all fields, invalid/missing paths are
reported safely, and TUI/GUI can select a profile and reach update flow.

### C16 — Optional rollback history (opt-in only)

- Off by default. When enabled, keep old replaced files/state for the previous
  version and allow rollback, showing disk usage and allowing cleanup.

Ready when disabled mode creates no history; enabled mode restores previous
files after a simulated bad update; disk usage is reported; cleanup removes
history.

### C17 — Optional include/exclude filters (opt-in only)

- Off by default. Optional glob include/exclude patterns restrict which archive
  entries are installed/updated; warns that partial installs can break the
  program and shows the effective filter in the plan. Filters apply to
  archive/torrent sources; share-code folder shares have no archive entries and
  reject active filters.

Ready when tests verify included/excluded entries are applied/skipped, deletion
respects filtered expected files safely, warnings appear, and default no-filter
behavior is unchanged.

### C18 — Multi-volume archives

- List/extract split archives (for example `.7z.001`, split ZIP, multi-part RAR)
  through the existing reinstall path, with clear errors for missing volumes.

Ready when integration fixtures for supported split formats install/update
correctly and missing-volume errors are explicit.

### C19 — Diagnostics and logs (`doctor`)

- Provide environment checks (7z/rar availability, permissions, free space,
  network/port, archive readability) and an opt-in/readable log file to help
  another person troubleshoot; default does not write large logs.

Ready when `doctor` reports pass/fail per check with actionable messages,
log output can be enabled and contains operation phases without secrets, and
default runs create no large log files.

### C20 — SHA-256 fingerprint and signature verification

- Display SHA-256 fingerprints for archives/shares and verify provided expected
  hashes/signatures before extracting or sharing; mismatch fails loudly.

Ready when tests verify matching hash succeeds, wrong hash fails before target
changes, share code carries/checks fingerprint, and UI shows fingerprint.

### C21 — Balanced TUI and GUI visual design

- Both TUI and GUI share a cohesive dark graphite + warm-amber (`#E0A458`)
  palette without raw ANSI defaults, hue gradients, or dead empty voids.
- TUI uses a calm, centered OpenCode-inspired composition with readable spacing,
  clear active-row highlighting, Unicode progress gauges, and concise bottom
  hints; existing `Model::regions()` hit-testing and mouse controls continue to
  work.
- GUI uses a larger, comfortable type scale, balanced proportions (no cramped
  left column with empty right space), structured cards, a 2-column options
  layout for torrent/share sources, a metric-tile Disk impact card, and crisp
  confirmation modals.

Ready when `tui_view`, `gui_view`, `tui_model`, `gui_state`, and `gui_app` pass
with zero clippy warnings.

### C22 — Built-in interactive file and folder picker

- Users can browse and choose archives (`.zip`, `.7z`, `.rar`, numbered
  multi-volume hints), `.torrent` files, target directories, and share folders
  without typing paths manually; manual path editing remains available.
- Implemented as a shared pure-Rust, zero-dependency picker (`src/picker.rs`)
  inspired by `fzf` / `ncdu` / `gdu`: instant live substring filter, sorted
  directories-first listing with file sizes; directory sizes are not recursively
  calculated. Keyboard navigation includes `↑↓`, `Enter` to open a directory or
  pick a file, `Backspace` / `..` to go up, `Esc` to cancel, and an explicit
  select-current-directory action in folder mode. Mouse clicks are supported.
- Accessible from both TUI and GUI on `Source` (Archive/Torrent), `Target`, and
  `Share folder` screens via a `Browse` button (and keyboard shortcut in TUI).

Ready when unit tests cover filtering, sorting, parent navigation, and
file/folder mode selection, and both TUI and GUI integrate the picker with
headless tests green.

## Limitations

- Selective piece-level update is ZIP-only; 7z/RAR use clean full reinstall.
- RAR extraction requires the external `7z` executable (no bundled UnRAR).
- Default atomic replacement temporarily needs space for the new version of the
  largest file being written and for torrent working data; both are distinct
  from permanent net change. The optional low-space mode trades this safety for
  lower temporary space.
- Rollback, include/exclude filters, wait-before-cleanup cache retention, resume
  data, and other optional artifacts exist only when explicitly enabled.
- Without an enabled manifest, first migration of a legacy install has no
  recorded file ownership; the default deletion warning/list lets the user
  choose what to keep.
- P2P peers must be mutually reachable (directly or through a VPN/port forward);
  GameUP does not promise automatic NAT traversal unless later specified.

## Agreed decisions

- Deletion policy (2026-12-15): show a warning and exact deletion list before
  modifying the target; default selection deletes all local files absent from
  the new archive; the user can choose which listed files to keep; the manifest
  is an optional additional mode, not the default mechanism.
- Disk-space policy (2026-12-15): default mode A (atomic, show net change and
  temporary peak, block below peak); optional mode C with explicit risk warning
  for low free space (replace in place, non-atomic).
- Interface priority (2026-12-15): TUI first, then GUI, then plain CLI, all
  directly over the shared library core.
- TUI stack and input (2026-12-15): `ratatui` + `crossterm` with a UI-independent
  state/model layer for headless tests; keyboard is primary and every action is
  keyboard-reachable, mouse control is also supported (OpenCode-style clicks,
  selections, scrolling) with keyboard equivalents for every mouse action.
- GUI stack (2026-12-15): `egui`/`eframe` native Rust over the same
  UI-independent state/model layer (no webview/Node), mouse and keyboard input,
  headless model/state tests plus Linux build and manual checklist.
- `PEC.md` naming (2026-12-15): typo for `SPEC.md`; no separate `PEC.md` file.
- Default resource behavior (2026-12-15): lightweight/no leftover caches or
  rollback copies by default; optional completion prompt to clean caches now or
  wait while the user checks the game works, then clean later.
- P2P transport (2026-12-15): option A — reuse BitTorrent engine; sender shares
  via simple share code (name, magnet/info-hash, sender IP:port, SHA-256) over
  direct ZeroTier/LAN peer connection; DHT/public tracker optional for internet.
  Sharing a folder directly with default-all-selected file/folder exclusions is
  required.
- Folder-sharing implementation mode (2026-12-15): option A — share the chosen
  folder directly as one multi-file torrent built from its selected files, with
  no temporary snapshot/delta archive. Excluded files/folders are omitted from
  the torrent. The receiver obtains the torrent metadata, computes local piece
  hashes using the same file order and piece layout, downloads only differing
  pieces, and writes only changed files atomically; the torrent's file list
  supplies the expected set for the C4 deletion warning/list.
- Visual polish and path picker (2026-12-27): graphite + warm-amber (`#E0A458`)
  theme shared across TUI and GUI; built-in pure-Rust `fzf`/`ncdu`-style
  interactive file/folder picker (no external `rfd`/GTK dependency) so pickers
  match the theme and stay headless-testable.
- Picker size scope (2026-12-27): show sizes for files only. Do not recursively
  calculate directory sizes so opening a picker stays responsive.
- Share code format (2026-12-19): one-line
  `gameup://share/1/<base64url(json)>`; the JSON payload holds `name`,
  `info_hash` (v1, hex), `peer` (`IP:port`), and `sha256` (hex SHA-256 of the
  bencoded info dictionary). The UI also displays each field separately for
  manual inspection. The receiver checks the fingerprint against fetched
  metadata before changing the target.

## Agreed optional features

All are accepted; optional-only features stay off by default:
- Auto-prefix detection, `verify`, resume interrupted updates, transfer limits,
  profiles/library, multi-volume archives, `doctor`/logs, SHA-256 verification.
- Rollback history and include/exclude filters are optional-only with warnings
  and visible disk cost.

## Open decisions

None. `PEC.md` was confirmed to mean `SPEC.md` (2026-12-15).

## Change process

Requirements change through this file first. Implementation tasks live in
[`PLAN.md`](PLAN.md), current status lives in [`PROGRESS.md`](PROGRESS.md), and
agent workflow rules live in [`AGENTS.md`](AGENTS.md). Tests are written before
the code for every new behavior.
