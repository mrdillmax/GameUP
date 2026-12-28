# Contributing to GameUP

GameUP is a Rust project with a small C++ binding to system `libtorrent-rasterbar`. All front-ends (TUI, GUI, CLI) call the library core directly. Read [AGENTS.md](AGENTS.md), [SPEC.md](SPEC.md), [PLAN.md](PLAN.md), and [CODING_STANDARDS.md](CODING_STANDARDS.md) before changing behavior.

## Build requirements

Common tools:

- Rust toolchain with Cargo
- `g++` with C++17 support
- `pkg-config` and system `libtorrent-rasterbar`
- Boost headers, found through `BOOST_ROOT`, `/usr/include`, `/usr/local/include`, or `~/.local/boost/include`
- `7z` (7-Zip) for 7z/RAR listing and extraction; `GAMEUP_7Z` overrides the executable path

`build.rs` honors the `CXX`, `AR`, and `PKG_CONFIG` environment overrides.

Linux:

```sh
sudo apt-get install -y --no-install-recommends \
  g++ pkg-config libtorrent-rasterbar-dev libboost-dev p7zip-full \
  libx11-dev libxi-dev libxcursor-dev libxrandr-dev libxinerama-dev \
  libxkbcommon-dev libxkbcommon-x11-dev libwayland-dev \
  libxcb1-dev libxcb-render0-dev libxcb-shape0-dev libxcb-xfixes0-dev
```

The X11 and Wayland packages build the `egui`/`eframe` desktop GUI.

Windows: build from an MSYS2 UCRT64 shell with these packages:

```sh
pacman -S --needed base-devel zip \
  mingw-w64-ucrt-x86_64-gcc mingw-w64-ucrt-x86_64-pkgconf \
  mingw-w64-ucrt-x86_64-libtorrent-rasterbar mingw-w64-ucrt-x86_64-boost \
  mingw-w64-ucrt-x86_64-rust mingw-w64-ucrt-x86_64-ntldd
```

The release workflow runs in `msystem: UCRT64`; see [.github/workflows/release.yml](.github/workflows/release.yml). The Windows zip bundles the MinGW runtime and third-party DLLs (libtorrent, Boost, OpenSSL, and others) found by `ntldd`.

## Build and run

```sh
cargo build --locked
cargo run --bin gameup          # terminal UI
cargo run --bin gameup-gui      # desktop GUI
cargo build --release --locked --bins
```

## Tests and checks

```sh
cargo test
cargo clippy --all-targets -- -D warnings
```

Integration tests use temporary directories and a local loopback seeder, so they need no external network. The 7z/RAR reinstall tests skip green when `7z` or `rar` is absent.

Enable the pre-commit hook once per clone:

```sh
git config core.hooksPath .githooks
```

The hook runs `cargo clippy --all-targets -- -D warnings` and `cargo test`.

## Documentation

- [README.md](README.md) and [README.uk.md](README.uk.md): end-user documentation
- [docs/tui-checklist.md](docs/tui-checklist.md): TUI controls and manual checks
- [docs/gui-checklist.md](docs/gui-checklist.md): GUI controls and manual checks
- [docs/zerotier-walkthrough.md](docs/zerotier-walkthrough.md): two-machine VPN sharing
- [SPEC.md](SPEC.md), [PLAN.md](PLAN.md), [PROGRESS.md](PROGRESS.md): capabilities, tasks, and status
