#!/usr/bin/env bash
# Prepare AUR package trees inside an archlinux:base-devel container.
# Must run as root in the container; makepkg runs as an unprivileged builder.
set -euo pipefail

repo_dir="/src"
version=""
source_tarball=""
bin_tarball=""
out_dir="/out"
build_user="gameup-aur-builder"

usage() {
  cat <<'EOF'
Usage: prepare-in-container.sh --repo DIR --version VERSION \
  --source-tarball FILE --bin-tarball FILE --out-dir DIR
Run packaging/aur/prepare.sh as a non-root user and copy the rendered
gameup/ and gameup-bin/ trees to --out-dir.
EOF
}

die() {
  echo "prepare-in-container.sh: $*" >&2
  exit 1
}

while [ "$#" -gt 0 ]; do
  case "$1" in
    --repo)
      [ "$#" -ge 2 ] || die "--repo requires a value"
      repo_dir="$2"
      shift 2
      ;;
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

[ "${EUID}" -eq 0 ] || die "prepare-in-container.sh must run as root inside the container"
[ -d "$repo_dir" ] || die "repository directory does not exist: $repo_dir"
[ -f "${repo_dir}/packaging/aur/prepare.sh" ] || die "missing packaging/aur/prepare.sh"
[ -n "$version" ] || die "--version is required"
[[ "$version" =~ ^[0-9][0-9A-Za-z.+~_-]*$ ]] || die "invalid version: $version"
[ -f "$source_tarball" ] || die "source tarball not found: $source_tarball"
[ -f "$bin_tarball" ] || die "binary tarball not found: $bin_tarball"
[ -n "$out_dir" ] || die "--out-dir is required"

work_dir="$(mktemp -d "${TMPDIR:-/tmp}/gameup-aur.XXXXXX")"
cleanup() {
  rm -rf -- "$work_dir"
}
trap cleanup EXIT

if id -u "$build_user" >/dev/null 2>&1; then
  build_home="$(getent passwd "$build_user" | cut -d: -f6)"
  [ -n "$build_home" ] || build_home="/var/lib/${build_user}"
else
  build_home="/var/lib/${build_user}"
  useradd --system --create-home --home-dir "$build_home" --shell /bin/bash "$build_user"
fi
mkdir -p "$build_home" "${work_dir}/out"
chown -R "${build_user}:" "$work_dir" "$build_home"

runuser -u "$build_user" -- env \
  HOME="$build_home" \
  PATH="$PATH" \
  bash "${repo_dir}/packaging/aur/prepare.sh" \
  --version "$version" \
  --source-tarball "$source_tarball" \
  --bin-tarball "$bin_tarball" \
  --out-dir "${work_dir}/out"

mkdir -p "$out_dir"
cp -a "${work_dir}/out/." "$out_dir/"
chmod -R a+rX "$out_dir"
echo "Prepared AUR package trees in ${out_dir}"
