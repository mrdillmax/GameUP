#!/usr/bin/env bash
# Build the Arch Linux gameup package inside an Arch Linux container.
#
# Usage:
#   build-in-container.sh [--repo DIR] [--out DIR] [--version VERSION]
#
# Defaults: --repo /src (or $REPO_DIR), --out /out (or $OUT_DIR),
# --version from Cargo.toml when omitted.
#
# Runs as root inside the container: installs build dependencies with pacman,
# builds both release binaries with Cargo into a temporary CARGO_TARGET_DIR
# outside the repo mount, builds gameup-${VERSION}-1-x86_64.pkg.tar.zst with
# makepkg (as an unprivileged user), copies it to the output directory, then
# installs it with pacman -U and smoke-checks both binaries. Temporary build
# files are removed on exit and nothing is written into the repo mount.
set -euo pipefail

REPO_DIR="${REPO_DIR:-/src}"
OUT_DIR="${OUT_DIR:-/out}"
VERSION=""
BUILD_USER="gameup-builder"

usage() {
  cat <<'EOF'
Usage: build-in-container.sh [--repo DIR] [--out DIR] [--version VERSION]

Options:
  --repo DIR       Repository source directory mounted read-only or read-write
                   (default: /src or $REPO_DIR).
  --out DIR        Directory for the built .pkg.tar.zst (default: /out or
                   $OUT_DIR).
  --version X.Y.Z  Package version; defaults to Cargo.toml's version.
  -h, --help       Show this help.

Environment:
  REPO_DIR, OUT_DIR
EOF
}

log() { printf '==> %s\n' "$*"; }
die() {
  printf 'error: %s\n' "$*" >&2
  exit 1
}

while [[ $# -gt 0 ]]; do
  case "$1" in
    --repo)
      [[ $# -ge 2 ]] || die "--repo requires a value"
      REPO_DIR="$2"
      shift 2
      ;;
    --out)
      [[ $# -ge 2 ]] || die "--out requires a value"
      OUT_DIR="$2"
      shift 2
      ;;
    --version)
      [[ $# -ge 2 ]] || die "--version requires a value"
      VERSION="$2"
      shift 2
      ;;
    -h | --help)
      usage
      exit 0
      ;;
    *) die "unknown argument: $1 (try --help)" ;;
  esac
done

[[ "${EUID}" -eq 0 ]] || die "build-in-container.sh must run as root inside an Arch Linux container"
[[ "$(uname -m)" == "x86_64" ]] || die "this packaging script targets x86_64"
[[ -d "$REPO_DIR" ]] || die "repository directory does not exist: $REPO_DIR"
REPO_DIR="$(cd -- "$REPO_DIR" && pwd)"
[[ -f "${REPO_DIR}/Cargo.toml" ]] || die "missing ${REPO_DIR}/Cargo.toml"
[[ -f "${REPO_DIR}/packaging/arch/PKGBUILD.in" ]] ||
  die "missing ${REPO_DIR}/packaging/arch/PKGBUILD.in"

if [[ -z "$VERSION" ]]; then
  VERSION="$(sed -n 's/^version = "\(.*\)"/\1/p' "${REPO_DIR}/Cargo.toml" | head -n 1)"
fi
[[ -n "$VERSION" ]] || die "could not determine version from ${REPO_DIR}/Cargo.toml"
[[ "$VERSION" =~ ^[0-9][0-9A-Za-z.+~_-]*$ ]] || die "invalid version: $VERSION"

mkdir -p "$OUT_DIR"
OUT_DIR="$(cd -- "$OUT_DIR" && pwd)"

if [[ ! -d /etc/pacman.d/gnupg ]]; then
  log "Initializing pacman keyring"
  pacman-key --init
  pacman-key --populate archlinux
fi

log "Installing build dependencies"
pacman -Syu --noconfirm --needed \
  base-devel rust pkgconf libtorrent-rasterbar boost gcc-libs \
  libx11 libxi libxcursor libxrandr libxinerama libxkbcommon libxkbcommon-x11 \
  wayland libxcb

WORK_DIR="$(mktemp -d "${TMPDIR:-/tmp}/gameup-arch.XXXXXX")"
cleanup() {
  rm -rf -- "$WORK_DIR"
}
trap cleanup EXIT

BUILD_HOME=""
if id -u "$BUILD_USER" >/dev/null 2>&1; then
  BUILD_HOME="$(getent passwd "$BUILD_USER" | cut -d: -f6)"
  [[ -n "$BUILD_HOME" ]] || BUILD_HOME="/var/lib/${BUILD_USER}"
else
  BUILD_HOME="/var/lib/${BUILD_USER}"
  useradd --system --create-home --home-dir "$BUILD_HOME" --shell /bin/bash "$BUILD_USER"
fi
mkdir -p "$BUILD_HOME"
CARGO_HOME="${WORK_DIR}/cargo-home"
CARGO_TARGET_DIR="${WORK_DIR}/target"
chown -R "${BUILD_USER}:" "$WORK_DIR" "$BUILD_HOME"

run_as_builder() {
  runuser -u "$BUILD_USER" -- env \
    HOME="$BUILD_HOME" \
    CARGO_HOME="$CARGO_HOME" \
    CARGO_TARGET_DIR="$CARGO_TARGET_DIR" \
    PATH="$PATH" \
    "$@"
}

log "Building release binaries"
run_as_builder cargo build --release --locked --bins \
  --manifest-path "${REPO_DIR}/Cargo.toml"

BIN_DIR="${CARGO_TARGET_DIR}/release"
for binary in gameup gameup-gui; do
  [[ -f "${BIN_DIR}/${binary}" ]] || die "missing built binary: ${BIN_DIR}/${binary}"
done

STAGE_DIR="${WORK_DIR}/stage"
install -D -m 755 "${BIN_DIR}/gameup" "${STAGE_DIR}/usr/bin/gameup"
install -D -m 755 "${BIN_DIR}/gameup-gui" "${STAGE_DIR}/usr/bin/gameup-gui"
install -D -m 644 "${REPO_DIR}/packaging/linux/gameup.desktop" \
  "${STAGE_DIR}/usr/share/applications/gameup.desktop"
install -D -m 644 "${REPO_DIR}/packaging/linux/gameup.svg" \
  "${STAGE_DIR}/usr/share/icons/hicolor/scalable/apps/gameup.svg"
install -D -m 644 "${REPO_DIR}/packaging/linux/gameup.png" \
  "${STAGE_DIR}/usr/share/icons/hicolor/256x256/apps/gameup.png"
install -D -m 644 "${REPO_DIR}/README.md" "${STAGE_DIR}/usr/share/doc/gameup/README.md"
install -D -m 644 "${REPO_DIR}/README.uk.md" "${STAGE_DIR}/usr/share/doc/gameup/README.uk.md"
if [[ -f "${REPO_DIR}/LICENSE" ]]; then
  install -D -m 644 "${REPO_DIR}/LICENSE" "${STAGE_DIR}/usr/share/doc/gameup/LICENSE"
fi

PKG_DIR="${WORK_DIR}/pkg"
mkdir -p "$PKG_DIR"
sed \
  -e "s/@VERSION@/${VERSION}/g" \
  -e "s|@STAGE@|${STAGE_DIR}|g" \
  "${REPO_DIR}/packaging/arch/PKGBUILD.in" > "${PKG_DIR}/PKGBUILD"

MAKEPKG_CONF="${WORK_DIR}/makepkg.conf"
if [[ -f /etc/makepkg.conf ]]; then
  sed "s/^PKGEXT=.*/PKGEXT='.pkg.tar.zst'/" /etc/makepkg.conf > "$MAKEPKG_CONF"
  if ! grep -q '^PKGEXT=' "$MAKEPKG_CONF"; then
    printf "PKGEXT='.pkg.tar.zst'\n" >> "$MAKEPKG_CONF"
  fi
else
  printf "PKGEXT='.pkg.tar.zst'\n" > "$MAKEPKG_CONF"
fi
chown -R "${BUILD_USER}:" "$WORK_DIR"

log "Building package with makepkg"
run_as_builder bash -c 'cd "$1" && makepkg --noconfirm --force --cleanbuild --config "$2"' \
  _ "$PKG_DIR" "$MAKEPKG_CONF"

PKG_FILE="$(find "$PKG_DIR" -maxdepth 1 -type f -name 'gameup-*.pkg.tar.zst' -print -quit)"
[[ -n "$PKG_FILE" ]] || die "makepkg did not produce a gameup-*.pkg.tar.zst package"
OUT_PKG="${OUT_DIR}/gameup-${VERSION}-1-x86_64.pkg.tar.zst"
install -m 644 "$PKG_FILE" "$OUT_PKG"

log "Installing package and smoke-checking"
pacman -U --noconfirm "$OUT_PKG"
version_output="$(gameup --version)"
[[ "$version_output" == *"${VERSION}"* ]] ||
  die "gameup --version returned unexpected output: ${version_output}"
command -v gameup-gui >/dev/null || die "gameup-gui was not installed"
test -x "$(command -v gameup-gui)"
test -f /usr/share/applications/gameup.desktop
[[ -f /usr/share/icons/hicolor/scalable/apps/gameup.svg ]]

log "Arch package written to ${OUT_PKG}"
