#!/usr/bin/env bash
# Builds the Last1 Panel Arch package from the current commit.
#   packaging/arch/build.sh <version> <output dir>
# Version has no dash (pacman): "0.1.0.r42". Run it as a regular user
# (makepkg won't run as root), on Arch or CachyOS.
set -euo pipefail

version=${1:?version}
out=${2:?output dir}
[[ $version =~ ^[0-9][0-9A-Za-z.]*$ ]] || { echo "bad version: $version" >&2; exit 2; }

root=$(git -C "$(dirname "$0")" rev-parse --show-toplevel)
mkdir -p "$out"
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

cp "$root/packaging/arch/PKGBUILD" "$root/packaging/arch/last1-panel.install" "$work/"
sed -i "s/^pkgver=.*/pkgver=$version/" "$work/PKGBUILD"

# release notes (tools/release-notes.sh) are dropped at the root by CI,
# they're not in git so add them to the tarball by hand
notes=()
[ -f "$root/release-notes.tsv" ] && notes=(--add-file="$root/release-notes.tsv")
git -C "$root" archive --format=tar.gz --prefix="last1-panel-$version/" "${notes[@]}" -o "$work/last1-panel-$version.tar.gz" HEAD

(cd "$work" && PKGDEST="$(realpath "$out")" makepkg --noconfirm --syncdeps --cleanbuild)
ls "$out"/last1-panel-*.pkg.tar.zst
