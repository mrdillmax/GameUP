#!/usr/bin/env bash
# Render the AUR package trees (gameup and gameup-bin) with release checksums
# and generate .SRCINFO with makepkg. Run on Arch Linux as a non-root user (or
# use prepare-in-container.sh inside archlinux:base-devel).
set -euo pipefail

version=""
source_tarball=""
bin_tarball=""
out_dir=""

usage() {
  cat <<'EOF'
Usage: prepare.sh --version VERSION --source-tarball FILE --bin-tarball FILE --out-dir DIR
Prepare gameup/PKGBUILD, gameup/.SRCINFO, gameup-bin/PKGBUILD,
gameup-bin/.SRCINFO, and the desktop/icon assets for AUR publication.
EOF
}

die() {
  echo "prepare.sh: $*" >&2
  exit 1
}

while [ "$#" -gt 0 ]; do
  case "$1" in
    --version)
      [ "$#" -ge 2 ] || die "--version requires a value"
      version="$2"
      shift 2
      ;;
    --source-tarball)
      [ "$#" -ge 2 ] || die "--source-tarball requires a value"
      source_tarball="$2"
      shift 2
      ;;
    --bin-tarball)
      [ "$#" -ge 2 ] || die "--bin-tarball requires a value"
      bin_tarball="$2"
      shift 2
      ;;
    --out-dir)
      [ "$#" -ge 2 ] || die "--out-dir requires a value"
      out_dir="$2"
      shift 2
      ;;
    -h|--help)
      usage
      exit 0
      ;;
    *)
      die "unknown argument: $1"
      ;;
  esac
done

[ "$(id -u)" -ne 0 ] || die "prepare.sh must run as a non-root user (makepkg refuses root)"
[ -n "$version" ] || die "--version is required"
[[ "$version" =~ ^[0-9][0-9A-Za-z.+~_-]*$ ]] || die "invalid version: $version"
[ -n "$source_tarball" ] || die "--source-tarball is required"
[ -n "$bin_tarball" ] || die "--bin-tarball is required"
[ -n "$out_dir" ] || die "--out-dir is required"
[ -f "$source_tarball" ] || die "source tarball not found: $source_tarball"
[ -f "$bin_tarball" ] || die "binary tarball not found: $bin_tarball"
command -v makepkg >/dev/null 2>&1 || die "makepkg is required (run on Arch or in archlinux:base-devel)"
command -v sha256sum >/dev/null 2>&1 || die "sha256sum is required"

script_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
repo_dir="$(cd "${script_dir}/../.." && pwd)"
source_template="${script_dir}/gameup/PKGBUILD.in"
bin_template="${script_dir}/gameup-bin/PKGBUILD.in"
desktop="${repo_dir}/packaging/linux/gameup.desktop"
svg="${repo_dir}/packaging/linux/gameup.svg"
png="${repo_dir}/packaging/linux/gameup.png"

for file in "$source_template" "$bin_template" "$desktop" "$svg" "$png"; do
  [ -f "$file" ] || die "missing required file: $file"
done

sha_of() {
  sha256sum "$1" | awk '{print $1}'
}

escape_sed_replacement() {
  printf '%s' "$1" | sed -e 's/[\\&|]/\\&/g'
}

version_esc="$(escape_sed_replacement "$version")"
source_sha="$(sha_of "$source_tarball")"
bin_sha="$(sha_of "$bin_tarball")"
desktop_sha="$(sha_of "$desktop")"
svg_sha="$(sha_of "$svg")"
png_sha="$(sha_of "$png")"

mkdir -p "$out_dir"
rm -rf "$out_dir/gameup" "$out_dir/gameup-bin"
mkdir -p "$out_dir/gameup" "$out_dir/gameup-bin"

sed \
  -e "s|@VERSION@|${version_esc}|g" \
  -e "s|@SOURCE_SHA256@|${source_sha}|g" \
  "$source_template" > "$out_dir/gameup/PKGBUILD"

sed \
  -e "s|@VERSION@|${version_esc}|g" \
  -e "s|@BIN_SHA256@|${bin_sha}|g" \
  -e "s|@DESKTOP_SHA256@|${desktop_sha}|g" \
  -e "s|@SVG_SHA256@|${svg_sha}|g" \
  -e "s|@PNG_SHA256@|${png_sha}|g" \
  "$bin_template" > "$out_dir/gameup-bin/PKGBUILD"

cp "$desktop" "$out_dir/gameup-bin/gameup.desktop"
cp "$svg" "$out_dir/gameup-bin/gameup.svg"
cp "$png" "$out_dir/gameup-bin/gameup.png"

for pkg in gameup gameup-bin; do
  if grep -Eq '@[A-Z_]+@' "$out_dir/${pkg}/PKGBUILD"; then
    die "unsubstituted placeholder remains in ${pkg}/PKGBUILD"
  fi
  (
    cd "$out_dir/${pkg}"
    makepkg --printsrcinfo > .SRCINFO
  )
  [ -s "$out_dir/${pkg}/PKGBUILD" ] || die "missing ${pkg}/PKGBUILD"
  [ -s "$out_dir/${pkg}/.SRCINFO" ] || die "missing ${pkg}/.SRCINFO"
done

echo "Prepared AUR package trees in $out_dir (version $version)"
