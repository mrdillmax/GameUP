# Contributing to GameUP

GameUP is a Rust project with a small C++ binding to system `libtorrent-rasterbar`. All front-ends (TUI, GUI, CLI) call the library core directly. Read [AGENTS.md](AGENTS.md), [SPEC.md](SPEC.md), [PLAN.md](PLAN.md), and [CODING_STANDARDS.md](CODING_STANDARDS.md) before changing behavior, and use the [documentation index](docs/README.md) to find the architecture, development, release, and maintenance guides.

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

The release workflow runs in `msystem: UCRT64`; see [.github/workflows/release.yml](.github/workflows/release.yml). The Windows zip bundles the MinGW runtime and third-party DLLs (libtorrent, Boost, OpenSSL, and others) found by `ntldd`. The Windows installer `gameup-VERSION-windows-x86_64-setup.exe` is built from that same bundle folder with Inno Setup 6 (`ISCC.exe` on `PATH`, at its default install location, or via the `ISCC` environment variable) and `packaging/windows/build-installer.sh`:

```sh
version="$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -n 1)"
bash packaging/windows/build-installer.sh \
  --version "$version" \
  --source-dir "dist/gameup-${version}-windows-x86_64" \
  --out-dir dist
# -> dist/gameup-${version}-windows-x86_64-setup.exe
```

## Build and run

```sh
cargo build --locked
cargo run --bin gameup          # terminal UI
cargo run --bin gameup-gui      # desktop GUI
cargo build --release --locked --bins
```

## Building Linux packages

The release workflow wraps the Ubuntu 22.04 release binaries into portable tarballs, `.deb`, `.rpm`, and CLI/GUI AppImages. To build the same artifacts locally on Linux x86_64, install `dpkg-dev`, `rpm`, `xz-utils`, and `file`, build the release binaries, and download the pinned linuxdeploy and appimagetool AppImages:

```sh
cargo build --release --locked --bins
curl -fsSL -o /tmp/linuxdeploy-x86_64.AppImage \
  https://github.com/linuxdeploy/linuxdeploy/releases/download/1-alpha-20251107-1/linuxdeploy-x86_64.AppImage
echo 'c20cd71e3a4e3b80c3483cef793cda3f4e990aca14014d23c544ca3ce1270b4d  /tmp/linuxdeploy-x86_64.AppImage' | sha256sum -c -
curl -fsSL -o /tmp/appimagetool-x86_64.AppImage \
  https://github.com/AppImage/appimagetool/releases/download/1.9.1/appimagetool-x86_64.AppImage
echo 'ed4ce84f0d9caff66f50bcca6ff6f35aae54ce8135408b3fa33abfc3cb384eb0  /tmp/appimagetool-x86_64.AppImage' | sha256sum -c -
chmod +x /tmp/linuxdeploy-x86_64.AppImage /tmp/appimagetool-x86_64.AppImage
LINUXDEPLOY=/tmp/linuxdeploy-x86_64.AppImage \
APPIMAGETOOL=/tmp/appimagetool-x86_64.AppImage \
  bash packaging/linux/build-packages.sh \
  --version "$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -n 1)" \
  --bin-dir target/release --out-dir dist --format ALL
```

Use `--format tar|deb|rpm|appimage` to build a subset. The AppImage tools run with `APPIMAGE_EXTRACT_AND_RUN=1`, so FUSE is not required; set `NO_STRIP=1` if linuxdeploy's bundled strip does not understand the host linker's metadata.

## Building AUR packages

The AUR packages `gameup` (source build) and `gameup-bin` (prebuilt release archive) are rendered by `packaging/aur/prepare.sh` from `packaging/aur/gameup/PKGBUILD.in` and `packaging/aur/gameup-bin/PKGBUILD.in`. Run it as a non-root user on Arch Linux (or use `packaging/aur/prepare-in-container.sh` in `archlinux:base-devel`) with the release tag tarball and the `gameup-VERSION-linux-x86_64.tar.gz` artifact; it computes checksums, copies the desktop/icon assets, and generates `.SRCINFO` with `makepkg --printsrcinfo`. Then `packaging/aur/push.sh` commits and pushes both package trees to `ssh://aur@aur.archlinux.org/<pkg>.git`. The release workflow does this automatically on `v*` tags when the `AUR_SSH_PRIVATE_KEY` repository secret holds an AUR SSH private key; manual runs only upload the `gameup-aur` artifact without pushing.

The Arch Linux package must be built in an Arch environment so it links against Arch's `libtorrent-rasterbar` soname. The helper script builds both binaries, runs `makepkg` as an unprivileged user, installs the resulting package with `pacman -U`, and smoke-checks it:

```sh
mkdir -p out && chmod 777 out
docker run --rm \
  -v "$PWD:/src:ro" -v "$PWD/out:/out" \
  archlinux:base-devel \
  bash /src/packaging/arch/build-in-container.sh \
    --repo /src --out /out --version 0.1.1
# -> out/gameup-0.1.1-1-x86_64.pkg.tar.zst
```

The release workflow can also run as a manual `workflow_dispatch` dry run: every job builds and smoke-checks its packages and uploads the merged `SHA256SUMS` artifact without publishing a GitHub Release. Pushing a `v*` tag publishes `dist/*` and `SHA256SUMS`. Start a dry run from the Actions tab or with `gh workflow run release.yml --ref master`.

## Tests and checks

```sh
cargo test
cargo clippy --all-targets -- -D warnings
cargo audit
```

Install `cargo-audit` once with `cargo install --locked --version 0.23.0
cargo-audit`; the Dependency audit workflow runs it on pushes, pull requests,
and weekly, and the release workflow runs it before publishing artifacts.

Integration tests use temporary directories and a local loopback seeder, so they need no external network. The 7z/RAR reinstall tests skip green when `7z` or `rar` is absent. Test coverage, fixtures, debugging tips, and platform notes are described in [docs/development.md](docs/development.md); [tests/docs.rs](tests/docs.rs) checks documentation links and synchronization points.

Enable the pre-commit hook once per clone:

```sh
git config core.hooksPath .githooks
```

The hook runs `cargo clippy --all-targets -- -D warnings` and `cargo test`.

## Documentation

The full documentation map lives in [docs/README.md](docs/README.md). Update the affected guides in the same change whenever commands, flags, paths, packages, or architecture change.

- [README.md](README.md) and [README.uk.md](README.uk.md): end-user documentation
- [docs/maintenance.md](docs/maintenance.md): runtime dependencies, doctor/logs, stored data, cleanup, troubleshooting
- [docs/architecture.md](docs/architecture.md): module map, data flows, invariants, extension points
- [docs/development.md](docs/development.md): build, tests, debugging, fixtures, platform notes
- [docs/release.md](docs/release.md): versioning, release workflow, local package builds, verification, hotfix/rollback
- [docs/tui-checklist.md](docs/tui-checklist.md): TUI controls and manual checks
- [docs/gui-checklist.md](docs/gui-checklist.md): GUI controls and manual checks
- [docs/zerotier-walkthrough.md](docs/zerotier-walkthrough.md): two-machine VPN sharing
- [SPEC.md](SPEC.md), [PLAN.md](PLAN.md), [PROGRESS.md](PROGRESS.md): capabilities, tasks, and status
