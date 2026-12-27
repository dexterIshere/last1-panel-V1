#!/usr/bin/env bash
# What linuxdeploy calls to turn the finished folder (AppDir) into the AppImage
# (Dockerfile): the launcher checked there, then the folder as squashfs. Same
# result as the official plugin, which is replaced in place on GitHub and
# downloads the launcher on every build.
#   $OUTPUT   file to write (set by "tauri build")
#   $VERSION  shown by the apps that manage AppImages
set -euo pipefail

case ${1:-} in
    # questions linuxdeploy asks every plugin
    --plugin-api-version) echo 0; exit 0 ;;
    --plugin-type) echo output; exit 0 ;;
    --appdir) appdir=${2:?missing AppDir} ;;
    --appdir=*) appdir=${1#*=} ;;
    *) echo "unknown option: ${1:-}" >&2; exit 2 ;;
esac
: "${OUTPUT:?missing output file}" "${VERSION:?missing version}"
runtime=/usr/local/share/appimage-runtime-x86_64

# the menu entry at the root is a link: make it a file and add the version
entries=("$appdir"/*.desktop)
if [ "${#entries[@]}" != 1 ] || [ ! -f "${entries[0]}" ]; then
    echo "one menu entry expected in $appdir" >&2
    exit 1
fi
entry=$(sed '/^X-AppImage-Version=/d' "${entries[0]}")
rm "${entries[0]}"
printf '%s\nX-AppImage-Version=%s\n' "$entry" "$VERSION" >"${entries[0]}"

image=$(mktemp)
trap 'rm -f "$image"' EXIT
mksquashfs "$appdir" "$image" -root-owned -noappend -comp zstd -mkfs-time 0 -no-progress -quiet
cat "$runtime" "$image" >"$OUTPUT"
chmod 0755 "$OUTPUT"
