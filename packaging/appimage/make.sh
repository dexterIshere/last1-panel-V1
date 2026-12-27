#!/usr/bin/env bash
# Builds the Last1 Panel AppImage from this checkout, in the container of the
# Dockerfile. The CI and a PC (Docker needed) run this same command:
#   packaging/appimage/make.sh <version> <output dir>
# Leaves Last1Panel_<version>_amd64.AppImage in the output dir.
set -euo pipefail

version=${1:?missing version}
out=${2:?missing output dir}
here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/../.." && pwd)
mkdir -p "$out"
out=$(cd "$out" && pwd)

docker build --target build --tag last1-panel-appimage "$here"

work=$(docker volume create)
trap 'docker volume rm --force "$work" >/dev/null' EXIT
container() {
    docker run --rm --env VERSION="$version" --env HOST_UID="$(id -u)" --env HOST_GID="$(id -g)" \
        --volume "$root:/src:ro" --volume "$out:/out" --volume "$work:/work" "$@"
}
container last1-panel-appimage fetch
container --network none last1-panel-appimage build
