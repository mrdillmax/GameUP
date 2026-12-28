# GameUP PROGRESS

Updated: 2026-12-28

## Current state

P0.1 and T1–T25 are complete (capabilities C1–C26). T26 (v0.1.1 release) is
in progress: version bumped to 0.1.1 in `Cargo.toml`/`Cargo.lock`, local gate
passed, and the tag/release verification is pending.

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
- Prebuilt releases (C23/T24): `.github/workflows/release.yml` builds Linux
  x86_64 on `ubuntu-22.04`, Windows x86_64 on `windows-latest` via MSYS2 UCRT64
  (MinGW-w64), and the Arch package in `archlinux:base-devel`; pins linuxdeploy
  `1-alpha-20251107-1` and appimagetool `1.9.1` with SHA-256 verification; runs
  `packaging/linux/build-packages.sh --format ALL`; smoke-checks tarballs, deb,
  rpm, and CLI/GUI AppImages; uploads all artifacts; and on `v*` tags publishes
  everything with merged `SHA256SUMS` via `softprops/action-gh-release`.
  `build.rs` supports `CXX`/`AR`/`PKG_CONFIG` overrides, MSYS2 Boost paths, and
  MinGW system libraries; `native/lt_shim.cpp` compiles against libtorrent
  2.0.5 (Ubuntu 22.04), 2.0.10, and 2.1.x. Previous workflow dry-run
  52209045747 (2026-12-28, `workflow_dispatch`) passed all jobs; T24 dry-runs
  52214798188 (missing `<libtorrent/load_torrent.hpp>`) and 52216430104
  (missing `torrent_flags::default_dont_download`) exposed two libtorrent 2.0.5
  API gaps on Ubuntu 22.04. `lt_shim.cpp` now parses torrent bytes through one
  shared helper (`load_torrent_buffer` when the header exists, otherwise the
  `torrent_info(buffer, size, ec)` constructor with `add_torrent_params.ti`)
  and uses `upload_mode` for metadata-only magnets before 2.0.8, clearing it
  after explicit piece priorities are applied. The shim syntax-checks against
  libtorrent v2.0.5 and v2.0.10 headers and builds against local 2.1.3.
  Workflow dry-run 52217983757 (2026-12-28, `workflow_dispatch`) passed
  all jobs and produced all 8 artifacts with a self-verified merged
  `SHA256SUMS` (downloaded and checked locally). The deb control no longer
  requires the nonexistent `libboost-json1.74.0` on Ubuntu 22.04.
- Linux packaging assets (C25/T23): freedesktop desktop entry and 256x256
  graphite/amber icon (`packaging/linux/`), reusable `build-packages.sh`
  (tar.gz/tar.xz, deb, rpm, CLI/GUI AppImages), RPM and Arch templates
  (`packaging/rpm/`, `packaging/arch/`) with an Arch container build script,
  and static contract tests in `tests/packaging.rs` covering the packaging
  assets, workflow jobs, smoke checks, pinned AppImage tooling, Arch container
  invocation, checksum coverage, and user/contributor docs.
- Docs: `SPEC.md`, `PLAN.md`, `PROGRESS.md`, `AGENTS.md`, `CODING_STANDARDS.md`,
  `CONTRIBUTING.md`, end-user `README.md` and `README.uk.md`, `docs/images/`
  banner and real TUI/GUI screenshots, `docs/tui-checklist.md`,
  `docs/gui-checklist.md`, `docs/zerotier-walkthrough.md`.
- Developer/maintainer/agent documentation set (C26/T25): `docs/README.md`
  (index), `docs/architecture.md` (exhaustive `src/**/*.rs` module map, data
  flows, invariants, persistence, extension points), `docs/development.md`
  (build/tests/fixtures/debugging/platforms), `docs/release.md` (versioning,
  workflow jobs, local package builds, artifact verification, hotfix/rollback),
  and `docs/maintenance.md` (runtime dependencies, 7-Zip, doctor/logs, stored
  settings/profiles/resume/history/work data, cleanup, troubleshooting). Both
  READMEs link the index and guides with equivalent docs links; `CONTRIBUTING.md`
  and `AGENTS.md` updated with the docs map, architecture incl. packaging/tests/
  docs, build/test/package/CI commands, release procedure pointers, and docs
  sync rules. Static contract tests in `tests/docs.rs` (Markdown link
  resolution, required docs, guide index links, complete source list, EN/UK
  README parity, AGENTS/CONTRIBUTING references).

## In progress

- T26: version bumped to 0.1.1; local gate (`cargo clippy --all-targets -- -D
  warnings`, `cargo test`, `cargo build --release --locked --bins`) passed;
  tag `v0.1.1` and release verification pending.

## Next

- Push `master`, tag/push `v0.1.1`, monitor the Release workflow, verify the
  published release artifacts and `SHA256SUMS`, and record the outcome.

## Blocked / Open questions

- None.
