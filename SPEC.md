# GameUP SPEC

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

All three call the Rust library core directly and perform the same actions. No
front-end spawns another front-end or shells out to CLI commands; TUI/GUI
bindings call core functions and consume core events in-process.

## Defaults and resource discipline

By default GameUP behaves like a careful manual update: fetch only needed data,
apply changes atomically where safe, and remove temporary work data after
success. No rollback copies, old-version archives, or long-lived caches are
created unless the user explicitly enables the corresponding optional feature.
Optional features expose their disk cost before use.

## Capabilities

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

### C2 — 7z/RAR clean full-reinstall fallback

- Detect 7z and RAR, list/diff changes for display, extract the whole archive
  into a sibling staging directory, and replace the old directory only after
  successful extraction.
- RAR extraction delegates to the external `7z` executable; no UnRAR library is
  linked or bundled.
- `--force-reinstall` uses the same clean path for ZIP and for torrents.

### C3 — Install and update commands

- `install` sets up a game/application in a new or empty directory; `--force`
  cleanly replaces a non-empty directory after explicit confirmation.
- `update` applies selective ZIP or clean 7z/RAR updates to an existing
  directory.
- Both work from a local archive or a `.torrent`/magnet source.

### C4 — Deletion of files missing from the new archive, with user choice

- By default, update finds every local file in the target root that is absent
  from the new archive and presents a warning with the exact list before
  modifying the target directory. The default selection deletes all of those
  files.
- Before deletion, the user can choose which listed files to keep; kept files
  are untouched and reported as kept. Behavior covers local archives, torrents,
  CLI/TUI/GUI, and the clean reinstall fallback (kept files are preserved across
  the staging swap too).
- A manifest is an optional extra mode (`.gameup-manifest`, not required for
  default operation) recording GameUP-installed files; the default
  warning/selection flow remains unchanged.
- Path traversal entries can never delete outside the target root.

### C5 — Accurate disk-space reporting

- Default atomic mode (A): report target filesystem free/total space, the
  **net permanent change** in used space (new/changed bytes minus bytes freed by
  removed/replaced files), and the **temporary peak** needed during the update
  (largest replaced file's temp copy plus torrent work data if on the same
  filesystem) as separate numbers. Block/warn before work if free space is
  below the temporary peak.
- Optional low-space/economical mode (C, off by default): the user may choose
  it only after an explicit risk warning; old files are removed before writing
  new ones so only roughly the net change is needed, accepting that a crash or
  power loss during the write can corrupt those files.
- Plans and results use the same accounting; never present the sum of all
  changed file sizes as required free space when files replace existing ones.

### C6 — TUI

- Interactive terminal UI over the same core: choose local archive or torrent,
  target directory, prefix, plan changes with sizes/disk impact, toggle removal
  of version-deleted GameUP files and keep-user-files behavior, confirm, show
  progress, and show the final result.
- Keyboard is the primary input and every action is reachable from the
  keyboard; mouse control is also supported (click buttons/checkboxes/list rows,
  toggle selections, scroll, navigate screens) with keyboard equivalents for
  every mouse action.
- Built with `ratatui` + `crossterm` and a UI-independent state/model layer so
  flows can be tested headlessly.

### C7 — GUI

- Desktop GUI over the same core with the same plan/options/progress/result
  flows as C6, including disk impact and deletion controls. Built with
  `egui`/`eframe` (native Rust, no webview/Node dependency); mouse and keyboard
  input supported. Shipped as a separate `gameup-gui` binary; the bare `gameup`
  entry stays the TUI.
- The GUI owns its egui state layer (no I/O in it) and reuses the library core
  commands and workers directly; it does not share the TUI model. One window:
  screens are pages within it and confirmations are egui modal dialogs over the
  same window. There is no in-app help screen; procedure documentation lives in
  `docs/gui-checklist.md`.

### C8 — Peer-to-peer sharing of updates between people

- A sender can share an archive/update (or an existing folder directly) with
  another person over a reachable network (for example a ZeroTier virtual LAN)
  without a central tracker or manual torrent tooling. Share transport uses the
  BitTorrent engine with a copyable share code; DHT/public tracker is an
  explicit optional toggle for internet use.
- Share code format: one-line `gameup://share/1/<base64url(json)>`. The JSON
  payload holds `name`, `info_hash` (v1, hex), `peer` (`IP:port`), and `sha256`
  (hex SHA-256 of the bencoded info dictionary). The UI also displays each field
  separately. The receiver validates the fingerprint against fetched metadata
  before touching the target.
- When sharing a folder, the sender chooses the folder and sees a file/folder
  tree with everything selected by default; unchecking files/folders excludes
  them from the torrent entirely. The folder is shared directly as one
  multi-file torrent built from the selected files, with no temporary snapshot
  or delta archive.
- Receiver connects using the share code, obtains torrent metadata, computes
  local piece hashes over the same file order and piece layout, downloads only
  differing pieces, writes only changed files atomically, and handles deletions
  through the C4 warning/list/keep-selection policy using the torrent file list.
- Sharing works for ZIP, 7z, RAR, arbitrary archive content, and shared folders;
  no game-only assumptions.
- Private/VPN networks work through explicit peer addresses/discovery; no
  assumptions about public internet exposure.

### C9 — General non-game content

- The same install/update/selective/fallback flows work for arbitrary
  applications and archives, with `--prefix` optional and no hardcoded game
  layout assumptions.
- Docs and UI avoid implying game-only behavior.

### C10 — Lightweight defaults and deferred cleanup

- Default install/update leaves no rollback copies, old archives, or persistent
  caches; temporary work data is removed after success (and cleaned on failure
  when safe).
- Optional setting: after install/update show a completion prompt asking whether
  to delete temporary caches/extra files now or keep them while the user checks
  the result, with a later cleanup action that reports what it will remove and
  frees it. Off by default / explicit per settings.
- No optional feature (rollback, filters, resume cache, etc.) stores data on
  disk unless enabled, and disabling/cleaning it removes its data.

### C11 — Automatic prefix detection

- When the archive has one obvious root folder and no prefix was given, propose
  and apply it automatically (with the detected prefix shown in the plan); for
  multi-root archives keep behavior explicit.

### C12 — Integrity verification and repair (`verify`)

- Check the installed target against the archive/recorded data and report
  missing, size-mismatched, or CRC-mismatched files; repair only those files
  through the existing selective/fallback pipeline.

### C13 — Resume interrupted updates

- Opt-in: persist torrent resume state and downloaded pieces when an update is
  interrupted, and offer to continue from that state on the next run; default
  successful completion removes the resume data.

### C14 — Transfer limits and network settings

- Configurable download/upload limits, connection limits, and listen port for
  seeding/leeching, persisted in settings and exposed in CLI, TUI, and GUI.

### C15 — Profiles and library

- Remember named target directories, source descriptors (local archive/torrent/
  magnet/share code), prefix, and options; list saved entries and launch
  plan/update/verify for them.

### C16 — Optional rollback history (opt-in only)

- Off by default. When enabled, keep old replaced files/state for the previous
  version and allow rollback, showing disk usage and allowing cleanup.

### C17 — Optional include/exclude filters (opt-in only)

- Off by default. Optional glob include/exclude patterns restrict which archive
  entries are installed/updated; warns that partial installs can break the
  program and shows the effective filter in the plan. Exclude wins over include;
  filtered-out entries remain expected files for deletion safety. Filters apply
  to archive/torrent sources; share-code folder shares reject active filters.

### C18 — Multi-volume archives

- List/extract split archives (for example `.7z.001`, multi-part RAR) through
  the existing reinstall path, with clear errors for missing volumes. Split ZIP
  volumes are rejected clearly.

### C19 — Diagnostics and logs (`doctor`)

- Provide environment checks (7z/rar availability, permissions, free space,
  network/port, archive readability) and an opt-in/readable log file to help
  another person troubleshoot; default does not write large logs.

### C20 — SHA-256 fingerprint and signature verification

- Display SHA-256 fingerprints for archives/shares and verify provided expected
  hashes/signatures before extracting or sharing; mismatch fails loudly.

### C21 — Balanced TUI and GUI visual design

- Both TUI and GUI share a dark graphite + warm-amber (`#E0A458`) palette
  without raw ANSI defaults, hue gradients, or dead empty voids.
- TUI uses a calm, centered composition with readable spacing, clear active-row
  highlighting, Unicode progress gauges, and concise bottom hints; existing
  `Model::regions()` hit-testing and mouse controls continue to work.
- GUI uses a larger type scale, balanced proportions, structured cards, a
  metric-tile Disk impact card, and crisp confirmation modals.

### C22 — Built-in interactive file and folder picker

- Users can browse and choose archives (`.zip`, `.7z`, `.rar`, numbered
  multi-volume hints), `.torrent` files, target directories, and share folders
  without typing paths manually; manual path editing remains available.
- Implemented as a shared pure-Rust, zero-dependency picker (`src/picker.rs`):
  instant live substring filter, directories-first sorted listing with file
  sizes; directory sizes are not recursively calculated. Keyboard navigation
  includes `↑↓`, `Enter`, `Backspace` / `..`, `Esc`, and an explicit
  select-current-directory action in folder mode. Mouse clicks are supported.
- Accessible from both TUI and GUI on `Source`, `Target`, and `Share folder`
  surfaces via a `Browse` button (and keyboard shortcut in TUI).

### C23 — Prebuilt releases for Linux and Windows

- A GitHub Actions workflow triggers on tags matching `v*` (and manual
  `workflow_dispatch` dry runs) and builds release binaries:
  - Linux x86_64 on `ubuntu-22.04` (an older glibc baseline than the rolling
    `ubuntu-latest` image), including the C25 packages and AppImages.
  - Windows x86_64 on `windows-latest` using MSYS2/MinGW (`g++`,
    `pkg-config`, `libtorrent-rasterbar`, Boost available there).
- Both `gameup` and `gameup-gui` are built for each platform and published to
  the GitHub Release for the tag as `.tar.gz`/`.tar.xz`, `.deb`, `.rpm`,
  `.pkg.tar.zst`, CLI/GUI AppImages (Linux, C25), and a portable `.zip` plus an
  Inno Setup `.exe` installer (Windows), plus a checksum file covering all
  artifacts. The Windows installer installs per user without administrator
  rights, creates Start menu shortcuts for the GUI and terminal UI, optionally
  creates a desktop shortcut and adds the install folder to `PATH`, and
  includes an uninstaller; the same bundle folder produces both Windows
  artifacts.
- `build.rs` and `native/` are adapted for Windows toolchains: compiler and
  archiver selection, C++ runtime linking (`-lstdc++` vs Windows equivalent),
  and Boost/libtorrent discovery paths without relying on Linux-only paths.
- `native/lt_shim.cpp` compiles against libtorrent 2.0.5 (Ubuntu 22.04),
  2.0.10, and 2.1.x. Torrent bytes are parsed through one shared helper using
  `load_torrent_buffer` when `<libtorrent/load_torrent.hpp>` is available and
  the `torrent_info(buffer, size, error_code)` constructor with
  `add_torrent_params.ti` otherwise. Before 2.0.8, metadata-only magnet sessions
  use `upload_mode` instead of `default_dont_download` and clear it after the
  caller applies explicit piece priorities.
- The release workflow also prepares Arch User Repository packages `gameup`
  (source build from the release tag tarball) and `gameup-bin` (prebuilt Linux
  release archive), including desktop entry, icons, READMEs, checksums, and
  `.SRCINFO`; on `v*` tags it pushes both to AUR with the
  `AUR_SSH_PRIVATE_KEY` secret, while manual runs only upload the prepared
  trees as an artifact.
- CI verification: the workflow builds both targets cleanly on its own runners
  (manual `workflow_dispatch` or test tag), and the resulting archives contain
  both binaries and pass a basic `--version`/`--help` smoke check where the
  runner can execute them.

### C24 — End-user README in English and Ukrainian

- Repository root has `README.md` (English) and `README.uk.md` (Ukrainian),
  with equivalent content and language switcher links at the top.
- Written for end users (not developers or agents): what GameUP does, key
  features, install/download instructions from GitHub Releases, and quick-start
  guides for the TUI and GUI.
- Includes a hero/banner image and real UI screenshots of TUI and GUI flows,
  stored under `docs/images/` (or equivalent assets folder) and embedded in both
  READMEs.
- Developer/build requirements move out of the README into a short
  `CONTRIBUTING.md` (or `docs/development.md`) linked from the READMEs; AGENTS
  keeps agent workflow rules.
- Authored with the `stop-slop` and `technical-documentation` skills; every
  claim, command, and flag matches current behavior.

### C25 — Linux distribution packages and AppImage

- The Linux release artifacts include, alongside the portable tar archive:
  - portable `.tar.gz` and `.tar.xz` archives with both binaries;
  - Debian/Ubuntu `.deb` package;
  - Fedora/RHEL/openSUSE `.rpm` package;
  - Arch Linux `.pkg.tar.zst` package built in an Arch Linux environment so it
    links against Arch's own `libtorrent-rasterbar` soname;
  - AppImage bundles for the terminal/CLI entry point (`gameup`) and the
    desktop GUI (`gameup-gui`), with third-party shared libraries bundled and
    the AppImage runtime tooling pinned in the workflow.
- Packages install `gameup` and `gameup-gui` under `/usr/bin`, plus a desktop
  entry (`/usr/share/applications/gameup.desktop`), the `gameup` icon under
  `/usr/share/icons/hicolor/`, and the README documentation. Package metadata
  carries the release version, description, and runtime dependencies.
- Each package format is smoke-checked in CI (inspect/extract/install and run
  `gameup --version` where the environment allows), and `SHA256SUMS` covers
  every published release artifact on all platforms.
- The release workflow downloads pinned linuxdeploy (`1-alpha-20251107-1`)
  and appimagetool (`1.9.1`) AppImages with SHA-256 verification, builds the
  Linux formats on `ubuntu-22.04`, builds the Arch package inside an
  `archlinux:base-devel` container, and smoke-checks every format. A manual
  `workflow_dispatch` dry run builds and uploads the merged `SHA256SUMS`
  artifact without publishing a release; `v*` tags publish `dist/*`.

### C26 — Developer, maintainer, and agent documentation

- The repository has a documentation set suitable for a maintained project:
  an architecture guide (module map, core data flows, invariants, extension
  points), development guide (build, test, debug, fixtures, platform notes),
  release and packaging guide (versioning, release workflow, local package
  builds, artifact verification, hotfix/rollback), and end-user
  maintenance/troubleshooting guide (runtime dependencies, `7z`, logs/doctor,
  stored settings/profiles/resume/history data, cleanup).
- `README.md` and `README.uk.md` link to the user and developer docs without
  drifting from current behavior.
- `AGENTS.md` reflects the current architecture, documentation map, release and
  packaging procedures, and workflow rules so agents can work autonomously and
  hand off reliably.

### C27 — Maintainability refactor

- The codebase is organized into focused modules with clear boundaries: the
  CLI, TUI, GUI, share, updater, reinstall, history, ZIP archive, and torrent
  layers are split into submodule directories instead of monolithic files.
- Public library APIs, CLI flags/subcommands, UI behavior, package artifacts,
  and existing tests stay behavior-compatible during the refactor; no feature
  behavior changes are bundled into refactor slices.
- Repeated low-level helpers are shared where they have identical semantics,
  and the architecture/module documentation and `AGENTS.md` track every source
  file. The full test suite, clippy gate, code review, and a release workflow
  dry run pass after the refactor.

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
  GameUP does not promise automatic NAT traversal.
- Prebuilt releases target Linux x86_64 and Windows x86_64; other platforms
  build from source. Linux packages share the Ubuntu 22.04 release build's
  glibc baseline, while the Arch package is built against Arch's current
  libraries. AppImages bundle third-party libraries but still need either FUSE
  (`libfuse2`) or `--appimage-extract-and-run` at runtime.
- Desktop GUI screen-reader accessibility (AccessKit) is currently disabled
  because accesskit on Linux still pulls `zbus` 5.x, which has an unfixed D-Bus
  DoS advisory (RUSTSEC-2026-0724); re-enable it once upstream supports
  `zbus >= 6.9`.

## Key policies

- Deletion: warn with the exact list before modifying the target; default
  deletes all local files absent from the new archive; user can keep chosen
  files; manifest is optional.
- Disk space: default atomic mode shows net permanent change and temporary peak
  and blocks below peak; optional low-space mode requires explicit risk
  confirmation and is non-atomic.
- Sharing: share code carries name, info-hash, peer address, and info-dict
  SHA-256; folder shares are direct multi-file torrents with excluded entries
  omitted; receiver validates the fingerprint before touching the target.
- Picker: show sizes for files only; never recursively calculate directory
  sizes.

## Change process

Requirements change through this file first. Remaining tasks live in
[`PLAN.md`](PLAN.md), current status lives in [`PROGRESS.md`](PROGRESS.md), and
agent workflow rules live in [`AGENTS.md`](AGENTS.md). Tests are written before
the code for every new behavior.
