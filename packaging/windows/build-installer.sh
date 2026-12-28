#!/usr/bin/env bash
# Build the Windows installer from a prepared portable bundle directory.
# Requires Inno Setup 6 (ISCC.exe) in PATH or at its default install location;
# ISCC can override the compiler path.
set -euo pipefail

version=""
source_dir=""
out_dir=""

usage() {
  cat <<'EOF'
Usage: build-installer.sh --version VERSION --source-dir DIR --out-dir DIR
Build gameup-VERSION-windows-x86_64-setup.exe with Inno Setup 6 (ISCC).
EOF
}

die() {
  echo "build-installer.sh: $*" >&2
  exit 1
}

while [ "$#" -gt 0 ]; do
  case "$1" in
    --version)
      [ "$#" -ge 2 ] || die "--version requires a value"
      version="$2"
      shift 2
      ;;
    --source-dir)
      [ "$#" -ge 2 ] || die "--source-dir requires a value"
      source_dir="$2"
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

[ -n "$version" ] || die "--version is required"
[[ "$version" =~ ^[0-9][0-9A-Za-z.+~_-]*$ ]] ||
  die "invalid version: $version"
[ -n "$source_dir" ] || die "--source-dir is required"
[ -n "$out_dir" ] || die "--out-dir is required"
[ -d "$source_dir" ] || die "source directory does not exist: $source_dir"
[ -f "${source_dir}/gameup.exe" ] || die "missing ${source_dir}/gameup.exe"
[ -f "${source_dir}/gameup-gui.exe" ] || die "missing ${source_dir}/gameup-gui.exe"

script_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
template="${script_dir}/gameup.iss.in"
[ -f "$template" ] || die "missing template: $template"

iscc="${ISCC:-}"
if [ -z "$iscc" ]; then
  for candidate in \
    "$(command -v ISCC.exe 2>/dev/null || true)" \
    "$(command -v iscc 2>/dev/null || true)" \
    "/c/Program Files (x86)/Inno Setup 6/ISCC.exe" \
    "/c/Program Files/Inno Setup 6/ISCC.exe"; do
    if [ -n "$candidate" ] && [ -e "$candidate" ]; then
      iscc="$candidate"
      break
    fi
  done
fi
[ -n "$iscc" ] && [ -e "$iscc" ] ||
  die "Inno Setup 6 (ISCC.exe) not found; install it or set ISCC"

to_win_path() {
  if command -v cygpath >/dev/null 2>&1; then
    cygpath -w "$1"
  else
    printf '%s\n' "$1"
  fi
}

escape_sed_replacement() {
  printf '%s' "$1" | sed -e 's/[\\&|]/\\&/g'
}

mkdir -p "$out_dir"
# Inno Setup resolves relative defines against the generated .iss file, not
# the repository working directory, so pass absolute Windows paths.
source_dir="$(cd "$source_dir" && pwd)"
out_dir="$(cd "$out_dir" && pwd)"
source_win="$(escape_sed_replacement "$(to_win_path "$source_dir")")"
out_win="$(escape_sed_replacement "$(to_win_path "$out_dir")")"
version_esc="$(escape_sed_replacement "$version")"

tmp_dir="$(mktemp -d)"
trap 'rm -rf "$tmp_dir"' EXIT
iss_file="${tmp_dir}/gameup.iss"
sed \
  -e "s|@VERSION@|${version_esc}|g" \
  -e "s|@SOURCE_DIR@|${source_win}|g" \
  -e "s|@OUTPUT_DIR@|${out_win}|g" \
  "$template" > "$iss_file"

iss_win="$(to_win_path "$iss_file")"
# MSYS/Git Bash converts /Q into a path; keep option arguments literal.
MSYS_NO_PATHCONV=1 MSYS2_ARG_CONV_EXCL='*' "$iscc" /Q "$iss_win"

installer="${out_dir}/gameup-${version}-windows-x86_64-setup.exe"
[ -s "$installer" ] || die "installer was not produced: $installer"
echo "Built ${installer}"
