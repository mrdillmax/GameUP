#!/usr/bin/env bash
# Build Linux release packages from prebuilt GameUP binaries.
#
# Usage:
#   build-packages.sh --version VERSION --bin-dir DIR --out-dir DIR \
#     [--format ALL|tar|deb|rpm|appimage]
set -euo pipefail

SCRIPT_DIR="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd -- "${SCRIPT_DIR}/../.." && pwd)"
LINUX_ASSETS="${SCRIPT_DIR}"
RPM_SPEC_TEMPLATE="${REPO_ROOT}/packaging/rpm/gameup.spec.in"
MAINTAINER="GameUP contributors <gameup@example.invalid>"

VERSION=""
BIN_DIR=""
OUT_DIR=""
FORMAT="ALL"

usage() {
  cat <<'EOF'
Usage: build-packages.sh --version VERSION --bin-dir DIR --out-dir DIR [--format ALL|tar|deb|rpm|appimage]

Build Linux release artifacts from prebuilt gameup and gameup-gui binaries.

Options:
  --version VERSION   Release version embedded in package metadata.
  --bin-dir DIR       Directory containing prebuilt gameup and gameup-gui.
  --out-dir DIR       Directory where artifacts are written.
  --format FORMAT     One of ALL, tar, deb, rpm, appimage (default: ALL).
  -h, --help          Show this help.

Environment:
  LINUXDEPLOY         linuxdeploy AppImage path (default:
                      linuxdeploy-x86_64.AppImage from PATH).
  APPIMAGETOOL        appimagetool AppImage path (default:
                      appimagetool-x86_64.AppImage from PATH).
EOF
}

log() { printf '==> %s\n' "$*"; }
die() {
  printf 'error: %s\n' "$*" >&2
  exit 1
}

require_cmd() {
  command -v "$1" >/dev/null 2>&1 || die "required command not found: $1"
}

while [[ $# -gt 0 ]]; do
  case "$1" in
    --version)
      [[ $# -ge 2 ]] || die "--version requires a value"
      VERSION="$2"
      shift 2
      ;;
    --bin-dir)
      [[ $# -ge 2 ]] || die "--bin-dir requires a value"
      BIN_DIR="$2"
      shift 2
      ;;
    --out-dir)
      [[ $# -ge 2 ]] || die "--out-dir requires a value"
      OUT_DIR="$2"
      shift 2
      ;;
    --format)
      [[ $# -ge 2 ]] || die "--format requires a value"
      FORMAT="$2"
      shift 2
      ;;
    -h | --help)
      usage
      exit 0
      ;;
    *) die "unknown argument: $1 (try --help)" ;;
  esac
done

[[ -n "$VERSION" ]] || die "--version is required"
[[ "$VERSION" =~ ^[0-9][0-9A-Za-z.+~_-]*$ ]] || die "invalid version: $VERSION"
[[ -n "$BIN_DIR" ]] || die "--bin-dir is required"
[[ -n "$OUT_DIR" ]] || die "--out-dir is required"
case "$FORMAT" in
  ALL | tar | deb | rpm | appimage) ;;
  *) die "invalid --format '$FORMAT' (expected ALL|tar|deb|rpm|appimage)" ;;
esac

[[ -d "$BIN_DIR" ]] || die "binary directory does not exist: $BIN_DIR"
BIN_DIR="$(cd -- "$BIN_DIR" && pwd)"
for binary in gameup gameup-gui; do
  [[ -f "${BIN_DIR}/${binary}" ]] || die "missing prebuilt binary: ${BIN_DIR}/${binary}"
done

mkdir -p "$OUT_DIR"
OUT_DIR="$(cd -- "$OUT_DIR" && pwd)"

for asset in gameup.desktop gameup.svg gameup.png; do
  [[ -f "${LINUX_ASSETS}/${asset}" ]] || die "missing packaging asset: ${LINUX_ASSETS}/${asset}"
done
[[ -f "$RPM_SPEC_TEMPLATE" ]] || die "missing RPM spec template: ${RPM_SPEC_TEMPLATE}"
[[ -f "${REPO_ROOT}/README.md" ]] || die "missing ${REPO_ROOT}/README.md"
[[ -f "${REPO_ROOT}/README.uk.md" ]] || die "missing ${REPO_ROOT}/README.uk.md"

WORK_DIR="$(mktemp -d "${TMPDIR:-/tmp}/gameup-package.XXXXXX")"
cleanup() {
  rm -rf -- "$WORK_DIR"
}
trap cleanup EXIT

install_package_binaries() {
  local dest="$1"
  install -D -m 755 "${BIN_DIR}/gameup" "${dest}/usr/bin/gameup"
  install -D -m 755 "${BIN_DIR}/gameup-gui" "${dest}/usr/bin/gameup-gui"
}

install_tar_binaries() {
  local dest="$1"
  install -D -m 755 "${BIN_DIR}/gameup" "${dest}/gameup"
  install -D -m 755 "${BIN_DIR}/gameup-gui" "${dest}/gameup-gui"
}

install_common_assets() {
  local dest="$1"
  install -D -m 644 "${LINUX_ASSETS}/gameup.desktop" \
    "${dest}/usr/share/applications/gameup.desktop"
  install -D -m 644 "${LINUX_ASSETS}/gameup.svg" \
    "${dest}/usr/share/icons/hicolor/scalable/apps/gameup.svg"
  install -D -m 644 "${LINUX_ASSETS}/gameup.png" \
    "${dest}/usr/share/icons/hicolor/256x256/apps/gameup.png"
}

install_package_docs() {
  local dest="$1"
  install -D -m 644 "${REPO_ROOT}/README.md" "${dest}/usr/share/doc/gameup/README.md"
  install -D -m 644 "${REPO_ROOT}/README.uk.md" "${dest}/usr/share/doc/gameup/README.uk.md"
  if [[ -f "${REPO_ROOT}/LICENSE" ]]; then
    install -D -m 644 "${REPO_ROOT}/LICENSE" "${dest}/usr/share/doc/gameup/LICENSE"
  fi
}

build_tar() {
  require_cmd tar
  log "Building portable tar archives"
  local name="gameup-${VERSION}-linux-x86_64"
  local stage="${WORK_DIR}/tar/${name}"
  local gz="${OUT_DIR}/gameup-${VERSION}-linux-x86_64.tar.gz"
  local xz="${OUT_DIR}/gameup-${VERSION}-linux-x86_64.tar.xz"
  install_tar_binaries "$stage"
  install -D -m 644 "${REPO_ROOT}/README.md" "${stage}/README.md"
  install -D -m 644 "${REPO_ROOT}/README.uk.md" "${stage}/README.uk.md"
  if [[ -f "${REPO_ROOT}/LICENSE" ]]; then
    install -D -m 644 "${REPO_ROOT}/LICENSE" "${stage}/LICENSE"
  fi
  tar -czf "$gz" -C "${WORK_DIR}/tar" "$name"
  tar -cJf "$xz" -C "${WORK_DIR}/tar" "$name"
}

build_deb() {
  require_cmd dpkg-deb
  require_cmd find
  require_cmd awk
  log "Building Debian package"
  local root="${WORK_DIR}/deb/gameup_${VERSION}_amd64"
  install_package_binaries "$root"
  install_common_assets "$root"
  install_package_docs "$root"

  local bytes installed_kb
  bytes="$(find "${root}/usr" -type f -printf '%s\n' | awk '{ total += $1 } END { print total + 0 }')"
  installed_kb=$(( (bytes + 1023) / 1024 ))
  mkdir -p "${root}/DEBIAN"
  cat > "${root}/DEBIAN/control" <<EOF
Package: gameup
Version: ${VERSION}
Architecture: amd64
Maintainer: ${MAINTAINER}
Section: utils
Priority: optional
Installed-Size: ${installed_kb}
Depends: libc6, libstdc++6, libgcc-s1 | libgcc1, libtorrent-rasterbar2.0 | libtorrent-rasterbar2.0t64, libssl3 | libssl3t64
Description: selective archive and BitTorrent game/application updater
 GameUP installs and updates a directory from a local archive or a BitTorrent
 swarm, downloading only the pieces that cover new or modified files. ZIP
 archives are updated selectively; 7z/RAR archives fall back to a clean full
 reinstall through 7-Zip. Includes the terminal/TUI entry point (gameup) and
 the desktop GUI (gameup-gui).
EOF
  chmod 0644 "${root}/DEBIAN/control"
  dpkg-deb --build --root-owner-group "${root}" \
    "${OUT_DIR}/gameup_${VERSION}_amd64.deb"
}

build_rpm() {
  require_cmd rpmbuild
  log "Building RPM package"
  local topdir="${WORK_DIR}/rpm/topdir"
  local stage="${WORK_DIR}/rpm/stage"
  local spec="${topdir}/SPECS/gameup.spec"
  mkdir -p "${topdir}/BUILD" "${topdir}/BUILDROOT" "${topdir}/RPMS" \
    "${topdir}/SOURCES" "${topdir}/SPECS" "${topdir}/SRPMS"
  install_package_binaries "$stage"
  install_common_assets "$stage"
  install_package_docs "$stage"
  local license_install=""
  local license_file=""
  if [[ -f "${REPO_ROOT}/LICENSE" ]]; then
    license_install='install -m 0644 "%{gameup_stage}/usr/share/doc/gameup/LICENSE" %{buildroot}/usr/share/doc/gameup/LICENSE'
    license_file='/usr/share/doc/gameup/LICENSE'
  fi
  sed \
    -e "s/@VERSION@/${VERSION}/g" \
    -e "s|@LICENSE_INSTALL@|${license_install}|" \
    -e "s|@LICENSE_FILE@|${license_file}|" \
    "$RPM_SPEC_TEMPLATE" > "$spec"
  rpmbuild --define "_topdir ${topdir}" --define "gameup_stage ${stage}" -bb "$spec"
  local rpm_file="${topdir}/RPMS/x86_64/gameup-${VERSION}-1.x86_64.rpm"
  [[ -f "$rpm_file" ]] || die "rpmbuild did not produce ${rpm_file}"
  install -m 644 "$rpm_file" "${OUT_DIR}/gameup-${VERSION}-1.x86_64.rpm"
}

build_one_appimage() {
  local kind="$1"
  local binary="$2"
  local desktop_file="$3"
  local output_file="$4"
  local deploy_tool="$5"
  local image_tool="$6"
  local appdir="${WORK_DIR}/appimage/${kind}.AppDir"

  install -D -m 755 "${BIN_DIR}/${binary}" "${appdir}/usr/bin/${binary}"
  install -D -m 644 "$desktop_file" "${appdir}/usr/share/applications/gameup.desktop"
  install -D -m 644 "${LINUX_ASSETS}/gameup.png" \
    "${appdir}/usr/share/icons/hicolor/256x256/apps/gameup.png"
  install -D -m 644 "${LINUX_ASSETS}/gameup.svg" \
    "${appdir}/usr/share/icons/hicolor/scalable/apps/gameup.svg"

  APPIMAGE_EXTRACT_AND_RUN=1 "$deploy_tool" \
    --appdir "$appdir" \
    --executable "${appdir}/usr/bin/${binary}" \
    --desktop-file "$desktop_file" \
    --icon-file "${LINUX_ASSETS}/gameup.png"
  APPIMAGE_EXTRACT_AND_RUN=1 ARCH=x86_64 "$image_tool" "$appdir" "$output_file"
}

build_appimage() {
  local deploy_tool="${LINUXDEPLOY:-linuxdeploy-x86_64.AppImage}"
  local image_tool="${APPIMAGETOOL:-appimagetool-x86_64.AppImage}"
  require_cmd "$deploy_tool"
  require_cmd "$image_tool"
  log "Building AppImages"
  local cli_desktop="${WORK_DIR}/appimage/gameup-cli.desktop"
  mkdir -p "${WORK_DIR}/appimage"
  sed \
    -e 's/^Name=.*/Name=GameUP Terminal/' \
    -e "s/^GenericName=.*/GenericName=Game and Application Updater (Terminal)/" \
    -e 's/^Exec=.*/Exec=gameup/' \
    -e 's/^Terminal=.*/Terminal=true/' \
    "${LINUX_ASSETS}/gameup.desktop" > "$cli_desktop"
  if ! grep -q '^Terminal=true$' "$cli_desktop"; then
    printf 'Terminal=true\n' >> "$cli_desktop"
  fi

  local cli_out="${OUT_DIR}/gameup-${VERSION}-x86_64.AppImage"
  local gui_out="${OUT_DIR}/gameup-gui-${VERSION}-x86_64.AppImage"
  build_one_appimage cli gameup "$cli_desktop" "$cli_out" "$deploy_tool" "$image_tool"
  build_one_appimage gui gameup-gui "${LINUX_ASSETS}/gameup.desktop" "$gui_out" "$deploy_tool" "$image_tool"

  log "Smoke-checking AppImages"
  [[ -s "$cli_out" ]] || die "CLI AppImage was not created: $cli_out"
  [[ -s "$gui_out" ]] || die "GUI AppImage was not created: $gui_out"
  local version_output
  version_output="$("$cli_out" --appimage-extract-and-run --version)"
  [[ "$version_output" == *"${VERSION}"* ]] ||
    die "CLI AppImage --version returned unexpected output: ${version_output}"
  "$cli_out" --appimage-extract-and-run --help >/dev/null

  local inspect_dir="${WORK_DIR}/appimage/gui-inspect"
  mkdir -p "$inspect_dir"
  (cd "$inspect_dir" && "$gui_out" --appimage-extract >/dev/null)
  [[ -x "${inspect_dir}/squashfs-root/usr/bin/gameup-gui" ]] ||
    die "GUI AppImage does not contain usr/bin/gameup-gui"
}

if [[ "$FORMAT" == "ALL" ]]; then
  formats=(tar deb rpm appimage)
else
  formats=("$FORMAT")
fi

for fmt in "${formats[@]}"; do
  case "$fmt" in
    tar) build_tar ;;
    deb) build_deb ;;
    rpm) build_rpm ;;
    appimage) build_appimage ;;
  esac
done

log "Artifacts written to ${OUT_DIR}"
ls -l "$OUT_DIR"
