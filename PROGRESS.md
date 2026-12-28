# GameUP PROGRESS

Updated: 2026-12-28

## Current state

P0.1 and T1–T26 are complete (capabilities C1–C26). GameUP v0.1.1 was tagged
and published on 2026-12-28, and the Windows Inno Setup installer packaging
slice is committed. A behavior-preserving maintainability refactor (C27,
T27–T32) is complete and green: T27 (CLI split into `src/cli/` modules), T28
(TUI split into `model/`, `view/`, and `app/` submodules), T29 (GUI split), T30
(`src/share/` and `src/updater/` splits), T31 (remaining core modules split
into `ziparch/`, `torrent/`, `lt/`, `reinstall/`, and `history/`), and T32
(documentation sync, shared filesystem helper, full local gate, code review,
and release-workflow dry run).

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
  rpm, and CLI/GUI AppImages; builds the Windows portable zip plus an Inno Setup
  6 `.exe` installer (`packaging/windows/gameup.iss.in`,
  `packaging/windows/build-installer.sh`) and smoke-installs it silently;
  uploads all artifacts; and on `v*` tags publishes everything with merged
  `SHA256SUMS` via `softprops/action-gh-release`.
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
- Windows installer (C23 follow-up): Inno Setup 6 template and builder in
  `packaging/windows/` produce `gameup-VERSION-windows-x86_64-setup.exe`
  alongside the portable zip; per-user install without admin rights, Start
  menu shortcuts for GUI and terminal UI, optional desktop shortcut and `PATH`
  entry, and uninstaller with `PATH` cleanup. The Windows workflow job installs
  Inno Setup, builds both artifacts, smoke-installs the `.exe` into a temporary
  directory and checks both binaries plus `unins000.exe`; the release job
  verifies and checksums the installer too.
- AUR packages (C23 follow-up): `packaging/aur/` templates and scripts prepare
  `gameup` (source build) and `gameup-bin` (prebuilt release archive) with
  desktop entry, icons, READMEs, release checksums, and `makepkg --printsrcinfo`
  `.SRCINFO`. The `aur` release job uploads the prepared trees on every run and
  on `v*` tags pushes both packages to `aur.archlinux.org` with pinned host keys
  using the `AUR_SSH_PRIVATE_KEY` secret; manual runs never push. Publication is
  pending an AUR account (registration was temporarily closed) and the
  `AUR_SSH_PRIVATE_KEY` repository secret, so the user READMEs do not advertise
  AUR packages yet.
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

### T26 — v0.1.1 release (2026-12-28)

- Version bumped to `0.1.1` in `Cargo.toml` and `Cargo.lock`; stale Arch
  example commands updated; RPM template now handles optional `LICENSE` via
  placeholders substituted by `build-packages.sh`.
- Local gate passed: `cargo clippy --all-targets -- -D warnings`, `cargo test`,
  `cargo build --release --locked --bins`, bash syntax checks, and two-axis
  `code-review` (findings fixed).
- Commits/tags pushed: `7873166` (`T26: bump version to 0.1.1`) on `master`;
  annotated tag `v0.1.1`. Release workflow run 52220666392 concluded `success`
  (prepare, linux, windows, arch, release jobs all passed).
- GitHub Release: <https://github.com/mrdillmax/GameUP/releases/tag/v0.1.1>
  (published 2026-12-28T04:05:05Z, not draft/prerelease).
- Verified all eight artifacts plus `SHA256SUMS` are attached and non-empty;
  downloaded to `/tmp/opencode/release-v0.1.1` and `sha256sum -c SHA256SUMS`
  passed for all nine files:
  `gameup-0.1.1-linux-x86_64.tar.gz`, `gameup-0.1.1-linux-x86_64.tar.xz`,
  `gameup_0.1.1_amd64.deb`, `gameup-0.1.1-1.x86_64.rpm`,
  `gameup-0.1.1-1-x86_64.pkg.tar.zst`, `gameup-0.1.1-x86_64.AppImage`,
  `gameup-gui-0.1.1-x86_64.AppImage`, `gameup-0.1.1-windows-x86_64.zip`, and
  `SHA256SUMS`. Metadata checks confirm version `0.1.1` in the deb control,
  Arch `.PKGINFO`, RPM header, AppImage `--version` (`gameup 0.1.1`), and
  tarball contents.

### Security hardening (2026-12-28)

- Dependency audit is clean of vulnerabilities (`cargo audit` with 0
  vulnerabilities; one unmaintained-warning remains for transitive
  `ttf-parser` used by Wayland window decorations): upgraded `zip`
  dev-dependency 2.6.1 -> 9.10.1 and refreshed `Cargo.lock`; disabled `eframe`
  AccessKit to remove vulnerable `zbus` 5.x (RUSTSEC-2026-0724), with a comment
  to re-enable once upstream supports `zbus >= 6.9`, and kept eframe's Wayland
  `winit` defaults (`wayland-csd-adwaita`, `wayland-dlopen`) via a direct
  `winit` dependency. Recorded the AccessKit limitation in `SPEC.md`.
- Release workflow hardening: least-privilege top-level `contents: read` with
  `contents: write` only on the `release` job; all Actions pinned to full
  commit SHAs (current Node 24 releases); Arch image digest-pinned; Inno Setup
  pinned to 6.7.1; Linux job runs pinned `cargo-audit 0.23.0`. Added
  `.github/workflows/audit.yml` to run pinned `cargo audit` on pushes, pull
  requests, and weekly with read-only permissions, plus `.github/dependabot.yml`
  for weekly Cargo and GitHub Actions updates.
- Repository protection enabled: Dependabot alerts and automated security fixes,
  private vulnerability reporting, and rulesets for `master` and `v*` tags
  blocking force pushes and deletion (secret scanning and push protection were
  already enabled).
- Release dry run 52272708699 (`workflow_dispatch`) passed all jobs with the
  pinned actions and dependency audit; all nine artifacts plus `SHA256SUMS`
  were downloaded and verified locally. Dependency audit workflow run
  52272708087 passed on the same commit.

### T32 — Documentation sync, local gate, and dry run (2026-12-28)

- Synced `docs/architecture.md`, `docs/development.md`, `AGENTS.md`, and
  `PLAN.md` with the T27–T31 module layout; `AGENTS.md` lists every submodule
  leaf file and `SPEC.md` capability range is C1–C27. Added
  `src/fsutil.rs::remove_path_if_exists` to share the identical recursive
  remove helper used by history, resume, and reinstall.
- Two-axis `code-review` findings fixed: shared filesystem helper, complete
  `AGENTS.md` file map, `README.uk.md` in the prebuilt tarball and
  `gameup-bin` AUR package, and Windows installer argument/path handling under
  MSYS2.
- Local gate passed: `cargo test` (all suites), `cargo clippy --all-targets --
  -D warnings`, `cargo build --release --locked --bins`, `tests/docs.rs`, and
  `tests/packaging.rs`.
- Release workflow dry run 52263417110 (`workflow_dispatch`, commit `ecfeee9`)
  passed prepare, linux, windows, arch, aur, and release jobs. Downloaded all
  artifacts to `/tmp/opencode/release-t32`, verified all nine artifacts plus
  `SHA256SUMS` with `sha256sum -c SHA256SUMS`, confirmed both READMEs in the
  Linux tarball and both AUR PKGBUILDs, and confirmed the Windows setup `.exe`
  and portable `.zip` were built.
- First dry run 52260428800 exposed MSYS2 argument/path issues in the Windows
  installer script; fixed `/Q` conversion and resolved installer source/output
  paths to absolute Windows paths before regenerating the successful run.

## In progress

- None.

## Next

- None; see `PLAN.md` for completed slices.

## Blocked / Open questions

- None.
