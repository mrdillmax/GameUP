# Release and packaging guide

This guide is for maintainers cutting GameUP releases and for contributors
building the same artifacts locally. It matches
[.github/workflows/release.yml](../.github/workflows/release.yml),
[packaging/linux/build-packages.sh](../packaging/linux/build-packages.sh),
[packaging/arch/build-in-container.sh](../packaging/arch/build-in-container.sh),
[packaging/rpm/gameup.spec.in](../packaging/rpm/gameup.spec.in),
[packaging/arch/PKGBUILD.in](../packaging/arch/PKGBUILD.in), and
[Cargo.toml](../Cargo.toml). See also [development.md](development.md) and
[maintenance.md](maintenance.md).

## Versioning

- The crate version lives in `Cargo.toml` (`package.version`, currently
  `0.1.1`) and its resolved entry in `Cargo.lock`. Bump both together.
- On a `v*` tag push, the workflow derives the release version by stripping the
  leading `v` from the tag name (`v0.1.1` -> `0.1.1`); otherwise (manual
  `workflow_dispatch`) it reads `Cargo.toml`.
- Keep the Git tag version equal to the `Cargo.toml` version for a release.
- Package versions use the same version string. Debian package names are
  `gameup_VERSION_amd64.deb`; RPM and Arch use release number `1`; tarballs,
  AppImages, the Windows zip, and the Windows installer embed `VERSION`
  directly.
- Version strings accepted by the packaging scripts match
  `^[0-9][0-9A-Za-z.+~_-]*$`.

## Release artifacts

The workflow publishes nine artifacts plus `SHA256SUMS`:

| Artifact | Platform / notes |
| --- | --- |
| `gameup-VERSION-linux-x86_64.tar.gz` | Linux x86_64 portable bundle: `gameup-VERSION-linux-x86_64/` containing `gameup`, `gameup-gui`, `README.md` (and `LICENSE` if present). |
| `gameup-VERSION-linux-x86_64.tar.xz` | Same bundle, xz-compressed. |
| `gameup_VERSION_amd64.deb` | Debian/Ubuntu package, installs binaries, desktop entry, icons, READMEs. Depends: `libc6`, `libstdc++6`, `libgcc-s1 | libgcc1`, `libtorrent-rasterbar2.0 | libtorrent-rasterbar2.0t64`, `libssl3 | libssl3t64`. |
| `gameup-VERSION-1.x86_64.rpm` | RPM package generated from `packaging/rpm/gameup.spec.in`; requires `libtorrent-rasterbar`; same installed paths as the deb. |
| `gameup-VERSION-1-x86_64.pkg.tar.zst` | Arch Linux package built inside `archlinux:base-devel`; depends on Arch `libtorrent-rasterbar`, `boost-libs`, `gcc-libs`, `glibc`; same installed paths. |
| `gameup-VERSION-x86_64.AppImage` | Terminal/TUI + CLI AppImage with bundled shared libraries. |
| `gameup-gui-VERSION-x86_64.AppImage` | Desktop GUI AppImage with bundled shared libraries. |
| `gameup-VERSION-windows-x86_64.zip` | Windows x86_64 portable bundle: `gameup.exe`, `gameup-gui.exe`, `README.md` (and `LICENSE` if present), plus non-Windows DLLs discovered by `ntldd -R` under `/ucrt64/`. |
| `gameup-VERSION-windows-x86_64-setup.exe` | Windows x86_64 Inno Setup installer built from the same bundle folder: per-user install without administrator rights, Start menu shortcuts for GUI and terminal UI, optional desktop shortcut and `PATH` entry, and uninstaller. |
| `SHA256SUMS` | SHA-256 checksums covering every published artifact above. |

Installed GUI/package paths: `/usr/bin/gameup`, `/usr/bin/gameup-gui`,
`/usr/share/applications/gameup.desktop`,
`/usr/share/icons/hicolor/scalable/apps/gameup.svg`,
`/usr/share/icons/hicolor/256x256/apps/gameup.png`,
`/usr/share/doc/gameup/README.md`, and
`/usr/share/doc/gameup/README.uk.md` (plus `LICENSE` when present in the repo).
The desktop entry launches `gameup-gui`; the CLI AppImage uses a modified
desktop entry with `Terminal=true` and `Exec=gameup`.

## Release workflow

The workflow is triggered by pushing a `v*` tag or manually via
`workflow_dispatch`; it has `contents: write` permissions.

1. **prepare** (`ubuntu-latest`): resolves `VERSION` from the tag or
   `Cargo.toml` and exposes it to later jobs.
2. **linux** (`ubuntu-22.04`): installs build/package tools (including the
   X11/Wayland GUI headers, `p7zip-full`, `dpkg-dev`, `rpm`, `xz-utils`, `cpio`,
   `file`), downloads and SHA-256-verifies pinned AppImage tools, builds
   release binaries, smoke-checks them, runs
   `packaging/linux/build-packages.sh --format ALL`, smoke-checks the tarballs,
   deb, rpm, and both AppImages (including extracted GUI contents and `--version`
   output), and uploads `gameup-linux-x86_64`.
3. **windows** (`windows-latest`, MSYS2 UCRT64): installs MinGW/UCRT64
   toolchains and libtorrent/Boost, builds the release binaries, smoke-checks
   `gameup.exe --version/--help` and `gameup-gui.exe`, bundles `ntldd` DLLs
   under `/ucrt64/`, zips the bundle, installs Inno Setup 6, builds the
   installer with `packaging/windows/build-installer.sh`, silently installs it
   into a temporary directory to verify both executables and `unins000.exe`,
   and uploads the zip and installer as `gameup-windows-x86_64`.
4. **arch** (`ubuntu-latest`): runs
   `archlinux:base-devel` in Docker with the repository mounted read-only and
   an output directory mounted writable, executing
   `packaging/arch/build-in-container.sh --repo /src --out /out --version
   "$VERSION"`; uploads `gameup-arch-x86_64`.
5. **release** (`ubuntu-latest`, needs all four jobs): downloads and merges all
   artifacts into `dist/`, verifies all nine expected filenames are present and
   non-empty, builds `SHA256SUMS` over the exact allowed patterns
   (`gameup-*.tar.gz`, `gameup-*.tar.xz`, `gameup_*.deb`, `gameup-*.rpm`,
   `gameup-*.pkg.tar.zst`, `gameup-*.AppImage`, `gameup-*.zip`,
   `gameup-*-setup.exe`), rejects
   unexpected files, self-verifies checksums, uploads the
   `gameup-release-checksums` artifact, and on a `v*` tag publishes `dist/*` to
   the GitHub Release with generated release notes (`softprops/action-gh-release@v2`,
   `fail_on_unmatched_files: true`). A manual run builds and checks everything
   and uploads artifacts without publishing a GitHub Release.

Pinned AppImage tooling (verified with SHA-256 before use):

- `linuxdeploy-x86_64.AppImage` release `1-alpha-20251107-1`, SHA-256
  `c20cd71e3a4e3b80c3483cef793cda3f4e990aca14014d23c544ca3ce1270b4d`.
- `appimagetool-x86_64.AppImage` release `1.9.1`, SHA-256
  `ed4ce84f0d9caff66f50bcca6ff6f35aae54ce8135408b3fa33abfc3cb384eb0`.

Workflow environment sets `APPIMAGE_EXTRACT_AND_RUN=1` (no FUSE needed) and
`NO_STRIP=1` for linuxdeploy.

## Local package builds

### Linux packages

Install `dpkg-dev`, `rpm`, `xz-utils`, and `file`, build the release binaries,
and download the pinned linuxdeploy/appimagetool AppImages with the commands in
[CONTRIBUTING.md](../CONTRIBUTING.md#building-linux-packages). Then run:

```sh
LINUXDEPLOY=/tmp/linuxdeploy-x86_64.AppImage \
APPIMAGETOOL=/tmp/appimagetool-x86_64.AppImage \
  bash packaging/linux/build-packages.sh \
  --version "$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -n 1)" \
  --bin-dir target/release --out-dir dist --format ALL
```

`build-packages.sh` requires prebuilt `gameup` and `gameup-gui` in `--bin-dir`,
the packaging assets under `packaging/linux/`, the RPM spec template, and both
READMEs. `--format` accepts `ALL`, `tar`, `deb`, `rpm`, or `appimage`.
`LINUXDEPLOY` and `APPIMAGETOOL` override the AppImage tool paths (defaults:
`linuxdeploy-x86_64.AppImage` / `appimagetool-x86_64.AppImage` from `PATH`).
To build locally on non-Ubuntu 22.04 hosts while matching the release baseline,
use an Ubuntu 22.04 environment or container.

### Arch package

The Arch package must be built in an Arch environment so it links against Arch's
`libtorrent-rasterbar` soname. The helper script must run as root inside the
container on x86_64; it installs build dependencies with `pacman`, builds both
binaries as an unprivileged `gameup-builder` user into a temporary
`CARGO_TARGET_DIR` outside the repo mount, runs `makepkg`, copies
`gameup-VERSION-1-x86_64.pkg.tar.zst` to `--out`, installs it with `pacman -U`,
and smoke-checks `gameup --version`, `gameup-gui`, the desktop entry, and icon.
Defaults are `--repo /src` (or `REPO_DIR`), `--out /out` (or `OUT_DIR`), and
version from `Cargo.toml`:

```sh
mkdir -p out && chmod 777 out
docker run --rm \
  -v "$PWD:/src:ro" -v "$PWD/out:/out" \
  archlinux:base-devel \
  bash /src/packaging/arch/build-in-container.sh \
    --repo /src --out /out --version 0.1.1
# -> out/gameup-0.1.1-1-x86_64.pkg.tar.zst
```

### Windows zip and installer (manual equivalent)

From an MSYS2 UCRT64 shell after `cargo build --release --locked --bins`, copy
`target/release/gameup.exe`, `target/release/gameup-gui.exe`, `README.md` (and
`LICENSE` if present), plus every DLL reported by `ntldd -R` for both executables
whose path is under `/ucrt64/`, into a folder named
`gameup-VERSION-windows-x86_64`, then zip that folder (see the `windows` job in
[.github/workflows/release.yml](../.github/workflows/release.yml)).

With Inno Setup 6 installed, build the installer from that same bundle folder:

```sh
bash packaging/windows/build-installer.sh \
  --version VERSION \
  --source-dir dist/gameup-VERSION-windows-x86_64 \
  --out-dir dist
# -> dist/gameup-VERSION-windows-x86_64-setup.exe
```

The script substitutes `@VERSION@`, `@SOURCE_DIR@`, and `@OUTPUT_DIR@` into
`packaging/windows/gameup.iss.in` and invokes `ISCC.exe` (found on `PATH`, at
the default Inno Setup 6 location, or via the `ISCC` environment variable). The
installer uses `PrivilegesRequired=lowest`, installs under the per-user programs
directory, and offers an optional `PATH` entry that is removed on uninstall.

## Verifying artifacts

- Download `SHA256SUMS` and the artifacts you want, then on Linux/macOS:
  `sha256sum -c --ignore-missing SHA256SUMS` (or `sha256sum -c SHA256SUMS` from
  a directory with all ten files).
- The workflow itself checks every expected artifact exists and is non-empty,
  recomputes checksums, and verifies `sha256sum -c SHA256SUMS`.
- On Windows, compare
  `certutil -hashfile gameup-VERSION-windows-x86_64-setup.exe SHA256` (or the
  `.zip` portable archive) with the matching line in `SHA256SUMS`.
- Inspect packages before installing when needed: `dpkg-deb --info` /
  `--contents`, `rpm -qip` / `-qlp` / `rpm2cpio | cpio -idm`, `pacman -Qip` /
  `-Qlp`, and `tar -tf` for tarballs.
- Smoke-test on a clean system: `gameup --version` and `--help`; install/update a
  small ZIP fixture with an explicit target; launch both binaries and check the
  desktop entry/icon where applicable. AppImages can be inspected with
  `--appimage-extract` and run without FUSE via `--appimage-extract-and-run`.

## Release procedure

For an autonomous release explicitly authorized by the current plan (for
example T26), or by the user for a maintainer release:

1. Confirm `SPEC.md`, `PLAN.md`, `PROGRESS.md`, READMEs, and docs match behavior.
2. Bump `package.version` in `Cargo.toml` and update `Cargo.lock`.
3. Run the full gate:
   ```sh
   cargo clippy --all-targets -- -D warnings
   cargo test
   ```
   and run the `code-review` skill; fix findings first.
4. Update `PROGRESS.md` (and `PLAN.md` when tasks complete) and commit the
   release prep. Repository rule: agents never run `git push` unless the user's
   instructions or plan explicitly authorize that release push.
5. Optionally do a manual dry run first:
   `gh workflow run release.yml --ref master` (or Actions -> Release -> Run
   workflow). Dry runs publish no GitHub Release and upload all artifacts plus
   `gameup-release-checksums`.
6. Tag and push the release (when authorized):
   ```sh
   git tag -a v0.1.1 -m "GameUP v0.1.1"
   git push origin master
   git push origin v0.1.1
   ```
7. Watch the Release workflow for the tag. Confirm all jobs pass, all nine
   artifacts plus `SHA256SUMS` are attached to the GitHub Release, and the
   published `SHA256SUMS` verifies locally. Record the result in
   `PROGRESS.md`.

## Hotfix and rollback

- **Hotfix:** fix on `master` with tests, bump the patch version in
  `Cargo.toml`/`Cargo.lock`, run the full gate and review, update docs/status,
  then tag a new `vX.Y.Z` and let the workflow publish a new release. Never move
  or reuse a published tag; publish a new version instead.
- **Bad release artifacts:** if the workflow published a broken artifact,
  correct the source and publish a new patch release. If immediate removal is
  required, mark the GitHub Release as a draft/pre-release or delete that
  release entry and tag only as an explicit maintainer decision, and tell users
  which version is safe. Package managers should be pointed to the fixed
  version rather than silently replacing identical filenames under the same tag.
- **Bad update on a user's machine:** users with opt-in history can run
  `gameup rollback --target-dir DIR` to restore replaced/deleted files (or the
  previous tree for reinstall) and can clean stored copies with
  `gameup history --clear`. Users without history recover by reinstalling the
  previous archive with `gameup install`/`update` (or `--force-reinstall` when
  needed). See [maintenance.md](maintenance.md).
- **Package downgrade:** install the previous `.deb`/`.rpm`/Arch package version
  or replace the portable/AppImage binaries; remove the target's
  `.gameup-manifest` only if you intentionally want to reset GameUP ownership
  tracking. Never hand-edit `SHA256SUMS`; it is recomputed by the workflow.

## Release documentation sync checklist

When cutting a release, verify:

- `README.md` and `README.uk.md` list the same documentation links and current
  artifact names/flags.
- `AGENTS.md` and [docs/README.md](README.md) point to current guides.
- [docs/architecture.md](architecture.md) lists every `src/**/*.rs` file (checked
  by `tests/docs.rs`).
- `tests/packaging.rs` still passes against the workflow and packaging scripts.
- `PROGRESS.md` records the release outcome and remaining tasks.
