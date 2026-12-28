# GameUP PROGRESS

Updated: 2026-12-28

## Current state

P0.1 and T1–T23 are complete (capabilities C1–C24, plus the C25 Linux
packaging assets and reusable scripts); release workflow integration and docs
handoff remain in PLAN.md (T24–T26).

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
- Prebuilt releases (C23): `.github/workflows/release.yml` builds Linux
  x86_64 on `ubuntu-latest` and Windows x86_64 on `windows-latest` via
  MSYS2 UCRT64 (MinGW-w64), smoke-checks
  `gameup`, packages both binaries (plus MinGW DLLs on Windows and
  README/LICENSE when present), uploads artifacts, and on `v*` tags publishes
  `.tar.gz`/`.zip` with `SHA256SUMS` via `softprops/action-gh-release`;
  `build.rs` supports `CXX`/`AR`/`PKG_CONFIG` overrides, MSYS2 Boost paths, and
  MinGW system libraries; `native/lt_shim.cpp` compiles against both
  libtorrent 2.0.x and 2.1.x. Workflow dry-run 52209045747 (2026-12-28,
  `workflow_dispatch`) passed all jobs; artifacts contained both binaries per
  platform, Windows DLLs, and matching `SHA256SUMS`.
- Linux packaging assets (C25/T23): freedesktop desktop entry and 256x256
  graphite/amber icon (`packaging/linux/`), reusable `build-packages.sh`
  (tar.gz/tar.xz, deb, rpm, CLI/GUI AppImages), RPM and Arch templates
  (`packaging/rpm/`, `packaging/arch/`) with an Arch container build script,
  and static contract tests in `tests/packaging.rs`.
- Docs: `SPEC.md`, `PLAN.md`, `PROGRESS.md`, `AGENTS.md`, `CODING_STANDARDS.md`,
  `CONTRIBUTING.md`, end-user `README.md` and `README.uk.md`, `docs/images/`
  banner and real TUI/GUI screenshots, `docs/tui-checklist.md`,
  `docs/gui-checklist.md`, `docs/zerotier-walkthrough.md`.

## In progress

- None.

## Next

- T24: integrate Linux packaging builds into `.github/workflows/release.yml`.
- T25–T26: documentation set and version bump/release per `PLAN.md`.

## Blocked / Open questions

- None.
