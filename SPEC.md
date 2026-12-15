# GameUP SPEC

Status: Draft — requirements clarification in progress. Open decisions are listed
under [Open decisions](#open-decisions); resolve them with the user one topic at
a time before implementing the affected task in [`PLAN.md`](PLAN.md).

## Product

GameUP installs and updates a local directory (a game, an application, or any
archive content) from a local archive or from peers over BitTorrent. It prefers
selective ZIP updates that transfer and write only changed entries, reports
accurate sizes and disk impact, preserves user-owned files, and exposes the
same UI-agnostic core through CLI, TUI, and GUI.

The primary audience is games, but no behavior may assume files are games: any
folder/archive pair with an optional `--prefix` works.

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

- Report target filesystem free/total space, the **net permanent change** in
  used space (new/changed bytes minus bytes freed by removed/replaced files),
  and any **temporary peak** space needed by atomic temp files or torrent work
  files as a separate number.
- Do not present the sum of all changed file sizes as required free space when
  those files replace existing files.
- Warn clearly when either net or temporary peak does not fit; plans and
  results show the same accounting.

Ready when unit tests with synthetic file-size tables verify net delta and
temporary peak, CLI output on a replacement update shows a megabyte-scale net
change rather than the multi-gigabyte sum of replaced files, and a
low-free-space plan is rejected/reported before destructive work.

### C6 — TUI

- Interactive terminal UI over the same core: choose local archive or torrent,
  target directory, prefix, plan changes with sizes/disk impact, toggle removal
  of version-deleted GameUP files and keep-user-files behavior, confirm, show
  progress, and show the final result.

Ready when state-transition tests run headlessly (no real terminal required),
keybindings and confirmation flow are documented, every core operation is
reachable without memorizing CLI flags, and the TUI is exercised against at
least one local archive and one loopback torrent scenario.

### C7 — GUI

- Desktop GUI over the same core with the same plan/options/progress/result
  flows as C6, including disk impact and deletion controls.

Ready when the GUI builds on Linux, its state/model layer is covered by
automated tests, all C6 flows are reachable through widgets, and a documented
manual checklist passes against local archive and torrent sources.

### C8 — Peer-to-peer sharing of updates between people

- A sender can share an archive/update with another person over a reachable
  network (for example a ZeroTier virtual LAN) without a central tracker or
  manual torrent tooling; the receiver gets a simple link/token/address and can
  plan/update/install with selective downloading.
- Sharing works for ZIP, 7z, RAR, and arbitrary archive content; the sender
  seeds from the original archive and the receiver transfers only needed pieces
  for selective ZIP updates.
- Private/VPN networks work by allowing explicit peer addresses/discovery;
  no assumptions about public internet exposure.

Ready when an automated local/loopback two-process test covers sender share
creation, receiver discovery/connection, selective plan/update, and clean
teardown; a documented two-machine ZeroTier walkthrough works with firewall and
address instructions; and the UI exposes the share code/address and status.

### C9 — General non-game content

- The same install/update/selective/fallback flows work for arbitrary
  applications and archives, with `--prefix` optional and no hardcoded game
  layout assumptions.
- Docs and UI avoid implying game-only behavior.

Ready when an integration test installs and updates a non-game archive layout
and the README/UI terminology states support for any folder/archive.

## Limitations

- Selective piece-level update is ZIP-only; 7z/RAR use clean full reinstall.
- RAR extraction requires the external `7z` executable (no bundled UnRAR).
- Atomic replacement temporarily needs space for the new version of each file
  being written and for torrent working data; both are distinct from permanent
  net change.
- Without recorded installation state (first migration of a legacy install),
  GameUP cannot know which pre-existing files were installed by a previous
  version, so it preserves unknown files until state is established.
- P2P peers must be mutually reachable (directly or through a VPN/port forward);
  GameUP does not promise automatic NAT traversal unless later specified.

## Agreed decisions

- Deletion policy (2026-12-15): show a warning and exact deletion list before
  modifying the target; default selection deletes all local files absent from
  the new archive; the user can choose which listed files to keep; the manifest
  is an optional additional mode, not the default mechanism.

## Open decisions

- Disk accounting: exact definition/display of net change versus temporary peak
  and whether a non-atomic in-place mode is ever desirable.
- P2P sharing transport and UX: BitTorrent plus explicit peer/VPN address vs
  another direct-transfer mechanism; link/token format.
- TUI/GUI technology choices and packaging/test strategy.
- Whether `PEC.md` is intended as a separate file or is a typo for `SPEC.md`.

## Change process

Requirements change through this file first. Implementation tasks live in
[`PLAN.md`](PLAN.md), current status lives in [`PROGRESS.md`](PROGRESS.md), and
agent workflow rules live in [`AGENTS.md`](AGENTS.md). Tests are written before
the code for every new behavior.
