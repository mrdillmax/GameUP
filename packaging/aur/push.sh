#!/usr/bin/env bash
# Push prepared AUR package trees to aur.archlinux.org.
# Requires an AUR account and SSH access (set GIT_SSH_COMMAND/identity as needed).
set -euo pipefail

out_dir=""
version=""

usage() {
  cat <<'EOF'
Usage: push.sh --out-dir DIR --version VERSION
Commit and push the rendered gameup/ and gameup-bin/ trees from DIR to
ssh://aur@aur.archlinux.org/<pkg>.git (new repositories are created on first push).
EOF
}

die() {
  echo "push.sh: $*" >&2
  exit 1
}

while [ "$#" -gt 0 ]; do
  case "$1" in
    --out-dir)
      [ "$#" -ge 2 ] || die "--out-dir requires a value"
      out_dir="$2"
      shift 2
      ;;
    --version)
      [ "$#" -ge 2 ] || die "--version requires a value"
      version="$2"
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

[ -n "$out_dir" ] || die "--out-dir is required"
[ -n "$version" ] || die "--version is required"
[ -d "$out_dir" ] || die "output directory not found: $out_dir"
command -v git >/dev/null 2>&1 || die "git is required"

work_dir="$(mktemp -d)"
cleanup() {
  rm -rf -- "$work_dir"
}
trap cleanup EXIT

for pkg in gameup gameup-bin; do
  src="${out_dir}/${pkg}"
  [ -f "${src}/PKGBUILD" ] || die "missing ${src}/PKGBUILD"
  [ -f "${src}/.SRCINFO" ] || die "missing ${src}/.SRCINFO"
  remote="ssh://aur@aur.archlinux.org/${pkg}.git"
  repo="${work_dir}/${pkg}"
  if ! git clone --quiet "$remote" "$repo" 2>/dev/null; then
    # AUR creates the git repository on the first successful push.
    rm -rf "$repo"
    mkdir -p "$repo"
    git -C "$repo" init --quiet
    git -C "$repo" remote add origin "$remote"
  fi
  cp -a "${src}/." "$repo/"
  git -C "$repo" add -A
  if git -C "$repo" diff --cached --quiet; then
    echo "${pkg}: no changes to publish"
    continue
  fi
  git -C "$repo" \
    -c user.name="GameUP release bot" \
    -c user.email="gameup@example.invalid" \
    commit --quiet -m "Update ${pkg} to ${version}"
  git -C "$repo" push --quiet origin HEAD:master
  echo "${pkg}: pushed ${version} to AUR"
done
