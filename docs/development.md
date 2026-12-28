# Development guide

This guide covers building, testing, debugging, and modifying GameUP. Read
[AGENTS.md](../AGENTS.md), [SPEC.md](../SPEC.md), and
[CODING_STANDARDS.md](../CODING_STANDARDS.md) before changing behavior, and see
[architecture.md](architecture.md) for the module map and data flows.

## Build requirements

- Rust toolchain with Cargo (edition 2024).
- C++17 compiler (`g++`, or a MinGW-w64 target compiler on Windows).
- `pkg-config` and system `libtorrent-rasterbar` development files.
- Boost headers.
- `ar` archiver.
- `7z` (7-Zip) at runtime for 7z/RAR listing and extraction; `GAMEUP_7Z`
  overrides the executable path (per-command `--seven-zip PATH` is also
  available). ZIP updates use the built-in parser and need no 7-Zip.

[build.rs](../build.rs) compiles [native/lt_shim.cpp](../native/lt_shim.cpp)
against the system libtorrent and links it statically. Toolchain overrides:
`CXX`, `AR`, `PKG_CONFIG`, `BOOST_ROOT`, and `MINGW_PREFIX`. Boost is searched
through `BOOST_ROOT`, `pkg-config` include paths, the pkg prefix include
directory, standard system paths, MSYS2/MinGW prefixes, and
`$HOME/.local/boost/include` / `$HOME/.local/include`. MSVC
(`windows-msvc`) builds are rejected; use MinGW (`windows-gnu`).

### Linux setup

```sh
sudo apt-get install -y --no-install-recommends \
  g++ pkg-config libtorrent-rasterbar-dev libboost-dev p7zip-full \
  libx11-dev libxi-dev libxcursor-dev libxrandr-dev libxinerama-dev \
  libxkbcommon-dev libxkbcommon-x11-dev libwayland-dev \
  libxcb1-dev libxcb-render0-dev libxcb-shape0-dev libxcb-xfixes0-dev
```

The X11/Wayland development packages are needed for `egui`/`eframe`. Arch
Linux equivalents used by the packaging container include `base-devel`, `rust`,
`pkgconf`, `libtorrent-rasterbar`, `boost`, `gcc-libs`, and the X11/Wayland/xkb/
xcb libraries.

### Windows setup

Build from an MSYS2 UCRT64 shell:

```sh
pacman -S --needed base-devel zip \
  mingw-w64-ucrt-x86_64-gcc mingw-w64-ucrt-x86_64-pkgconf \
  mingw-w64-ucrt-x86_64-libtorrent-rasterbar mingw-w64-ucrt-x86_64-boost \
  mingw-w64-ucrt-x86_64-rust mingw-w64-ucrt-x86_64-ntldd
```

Run builds and tests inside the UCRT64 shell, as the release workflow does. The
Windows release zip bundles the non-Windows DLLs found by `ntldd -R` under
`/ucrt64/`.

### libtorrent compatibility

The C++ shim supports libtorrent 2.0.5 (Ubuntu 22.04 packages), 2.0.10, and
2.1.x. API differences are guarded with `LIBTORRENT_VERSION_NUM` and
`__has_include(<libtorrent/load_torrent.hpp>)`. Before 2.0.8, metadata-only
magnet loading uses `upload_mode` until explicit piece priorities are set.
Keep these guards when editing the shim, and syntax-check against older headers
when changing version-sensitive calls.

## Build and run

```sh
cargo build --locked
cargo run --bin gameup          # terminal UI
cargo run --bin gameup-gui      # desktop GUI
cargo run --bin gameup -- --help
cargo build --release --locked --bins
```

Bare `gameup` starts the TUI; `gameup COMMAND` runs the CLI. `gameup-gui` is the
separate desktop binary. Never make a front-end spawn another front-end or shell
out to `gameup` commands: all front-ends call the library core directly.

## Tests and checks

```sh
cargo test
cargo clippy --all-targets -- -D warnings
cargo audit
```

Install `cargo-audit` once with `cargo install --locked --version 0.23.0
cargo-audit`. The Dependency audit workflow runs the same audit on pushes, pull
requests, and a weekly schedule, and the release workflow runs it before
publishing artifacts; `.github/dependabot.yml` tracks weekly Cargo and GitHub
Actions updates, and workflow actions are pinned to full commit SHAs.

The pre-commit hook in [.githooks/pre-commit](../.githooks/pre-commit) runs the
same clippy command and `cargo test`. Enable it once per clone:

```sh
git config core.hooksPath .githooks
```

Clippy with `--all-targets` and `-D warnings` is a hard gate. Tests must be
genuine: investigate failures rather than weakening or faking checks.

### Test layout

| Test file | Focus |
| --- | --- |
| [`tests/integration.rs`](../tests/integration.rs) | ZIP parsing/diffing, selective updates, 7z reinstall fallback, loopback torrent seeding/update. |
| [`tests/network.rs`](../tests/network.rs) | Settings round-trip, network limits reaching the libtorrent shim, throttled loopback transfers. |
| [`tests/filters.rs`](../tests/filters.rs) | Include/exclude glob validation, matching, partial-install warning, selective/fallback/verify use. |
| [`tests/fingerprint.rs`](../tests/fingerprint.rs) | SHA-256 normalization, plan display, and pre-change verification failures. |
| [`tests/resume.rs`](../tests/resume.rs) | Opt-in partial torrent persistence, continuation, success cleanup, and discard. |
| [`tests/history.rs`](../tests/history.rs) | Opt-in selective/reinstall snapshots, rollback, listing, and cleanup. |
| [`tests/profile.rs`](../tests/profile.rs) | Profile persistence, validation, listing, and CLI profile commands. |
| [`tests/share.rs`](../tests/share.rs) | Folder share torrent build, share code, receive apply, deletions, fingerprint failures. |
| [`tests/verify.rs`](../tests/verify.rs) | Integrity reports and selective/fallback repair without deleting unrelated files. |
| [`tests/tui_model.rs`](../tests/tui_model.rs) | Headless TUI state transitions and commands. |
| [`tests/tui_view.rs`](../tests/tui_view.rs) | Ratatui rendering into a test backend and model/view hit-test parity. |
| [`tests/tui_app.rs`](../tests/tui_app.rs) | TUI glue: request mapping, target checks, torrent source resolution. |
| [`tests/tui_pty.rs`](../tests/tui_pty.rs) | Real `gameup` binary driven on a Unix pseudo-terminal (Unix-only). |
| [`tests/gui_state.rs`](../tests/gui_state.rs) | Headless GUI screen/state transitions, plan review, keep selection, errors. |
| [`tests/gui_app.rs`](../tests/gui_app.rs) | Headless GUI worker spawning, result delivery, panic-to-error handling, loopback plan/run. |
| [`tests/gui_view.rs`](../tests/gui_view.rs) | Real egui view driven with synthetic keyboard/mouse events, no display. |
| [`tests/packaging.rs`](../tests/packaging.rs) | Static packaging assets, workflow jobs, smoke checks, pins, checksums, and docs contract tests. |
| [`tests/docs.rs`](../tests/docs.rs) | Static documentation contract: local Markdown links, required guides, architecture source list, EN/UK README link parity, AGENTS/CONTRIBUTING references. |

Unit tests also live in library modules (`#[cfg(test)]`). Fixtures come from
temporary directories and mostly from the `zip` dev-dependency rather than
external tools; external tools are reserved for behavior under test (7z/RAR
reinstall). Integration tests use temp directories and a local loopback seeder
and require no external network. The 7z/RAR reinstall and verify tests skip
green when `7z` or `rar` is absent; this intentional skip is documented in
[AGENTS.md](../AGENTS.md) and [CODING_STANDARDS.md](../CODING_STANDARDS.md). If
you add another dependency on an optional tool, make it fail loudly or document
any intentional skip.

Run focused suites while iterating, for example:

```sh
cargo test --test integration
cargo test --test share -- --nocapture
cargo test --test docs
```

## Debugging

- Set `RUST_BACKTRACE=1` for Rust panics. Front-end worker panics are converted
  to visible error strings by `worker::guard_worker`; a frozen window or screen
  should be investigated in the worker body rather than worked around in the UI.
- Reproduce TUI/GUI failures headlessly first. `tui_model`/`tui_view`/`gui_state`/
  `gui_view` need no terminal or display; the pty layer in `tests/tui_pty.rs`
  adds terminal/render noise. When an end-to-end or pty test times out,
  reproduce the same sequence as a headless library-level test in a scratch test
  file under `tests/` (remove it before committing), fix the core issue, then
  restore the end-to-end wrapper.
- For local environment problems run `gameup doctor` (optionally `--archive
  PATH --log FILE`). Note that `doctor` checks `GAMEUP_7Z` and `7z`/`7zz`/`7za`
  on `PATH`, and binds `127.0.0.1` on `settings.listen_port`.
- Torrent debugging: use loopback peers (`gameup seed` plus `--peer
  127.0.0.1:PORT`), `--timeout`, `--resume`/`--discard-resume`, and `--work-dir`
  to inspect work data. `snapshot`/status details appear in progress events and
  CLI output.
- Packaging scripts have static contract tests in `tests/packaging.rs`; live
  package builds happen in the release workflow or locally (see
  [release.md](release.md)).
- When adding or renaming options, grep the old name across `src/`, tests,
  READMEs, docs, scripts, and workflows; update `SPEC.md` when behavior or
  requirements change and keep [PROGRESS.md](../PROGRESS.md) current.

## Platform notes

- **Linux:** Ubuntu 22.04 is the release baseline for glibc-compatible
  tarballs, `.deb`, `.rpm`, and AppImages; Arch builds in an Arch container
  against Arch libraries. GUI builds require X11/Wayland headers.
- **Windows:** MSYS2 UCRT64 / MinGW-w64 only; no MSVC. Runtime DLLs are bundled
  from the `/ucrt64/` tree via `ntldd`.
- **Other platforms:** build from source with system libtorrent, Boost, and
  C++17; release artifacts currently cover Linux and Windows x86_64 only.
- **7-Zip:** runtime optional for ZIP; required for 7z/RAR listing and
  extraction. Split ZIP volumes are rejected; `.7z.001`/`.rar.001` multi-volume
  sets are checked for missing volumes and handled through 7-Zip.
- **AppImage:** needs FUSE (`libfuse2`) or `--appimage-extract-and-run`. Local
  package scripts use `APPIMAGE_EXTRACT_AND_RUN=1`; set `NO_STRIP=1` if the
  bundled strip tool does not understand the host linker metadata.

## Code conventions

- Use `thiserror` in library modules and `anyhow` in the CLI binary.
- Keep large modules split into focused submodule directories (`src/cli/`,
  `src/tui/{model,view,app}/`, `src/gui/{state,view,app}/`, `src/ziparch/`,
  `src/torrent/`, `src/lt/`, `src/updater/`, `src/share/`, `src/reinstall/`,
  `src/history/`); preserve public exports and re-exports when moving code, and
  list every new source file in [architecture.md](architecture.md).
- Keep I/O-free state models testable (`tui::model`, `gui::state`) and keep
  shared behavior in the library/flow layer.
- Reject archive/delete paths that escape the target; never follow symlinked
  parents when writing shared files.
- Keep networking and piece selection out of ZIP parsing, diffing, and
  extraction.
- Write tests before implementation for new behavior or bug fixes (TDD): make
  the relevant test red, implement the smallest change, then refactor.
- Update docs in the same change when commands, paths, flags, or architecture
  change; `tests/docs.rs` guards link resolution and synchronization points.
