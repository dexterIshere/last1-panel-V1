#!/usr/bin/env bash
# Runs in the build container (Dockerfile next to it), on the sources mounted
# read-only at /src: builds the AppImage for $VERSION (same as the Arch
# package, "0.1.0.r42") into /out/Last1Panel_$VERSION_amd64.AppImage.
# On a PC:
#
#   docker build --tag last1-panel-appimage packaging/appimage
#   docker run --rm --env VERSION=0.1.0 --volume "$PWD:/src:ro" \
#     --volume "$PWD/dist:/out" last1-panel-appimage
#
# Same layout as the Arch package: the games tool (usr/bin/last1-panel-cli),
# nvibrant (usr/lib/last1-panel/nvibrant) and vkBasalt
# (usr/lib/last1-panel/vkbasalt). Last1 Panel installs them for the user on
# first launch (src-tauri/src/install.rs).
set -euo pipefail
: "${VERSION:?missing version}"
[[ $VERSION =~ ^[0-9][0-9A-Za-z.]*$ ]] || { echo "bad version: $VERSION" >&2; exit 2; }

# work on a copy: sources stay untouched and the host's node_modules and
# caches don't get mixed in
rsync --archive --delete \
    --exclude node_modules --exclude /build --exclude .svelte-kit \
    --exclude /dist --exclude /target \
    /src/ /work/
cd /work
bun install --frozen-lockfile

# lcms2 built in statically: the games tool runs outside the AppImage and
# can't rely on system libs. Also no local paths (username) in the binaries
export LCMS2_STATIC=1 RUSTFLAGS="--remap-path-prefix=/work=."
# this AppImage's version, for auto updates (core/src/update.rs)
export LAST1_PANEL_RELEASE=$VERSION
cargo build --locked --release -p last1-panel-core --bin last1-panel-cli

# nvibrant (MIT) and vkBasalt (zlib): same files and checksums as
# packaging/arch/PKGBUILD
nvibrant=1.3.0
vkbasalt=0.3.2.10
mkdir -p /tmp/nvibrant
curl -fsSL -o /tmp/nvibrant.whl \
    "https://files.pythonhosted.org/packages/5e/fc/453cf625d659ffaac14ef5a89edd5ac1d9e5ff3708c120efd4a3ac145b22/nvibrant-$nvibrant-py3-none-manylinux_2_17_x86_64.whl"
curl -fsSL -o /tmp/nvibrant-LICENSE "https://raw.githubusercontent.com/Tremeschin/nvibrant/v$nvibrant/license.txt"
curl -fsSL -o /tmp/vkBasalt.tar.gz \
    "https://github.com/DadSchoorse/vkBasalt/releases/download/v$vkbasalt/vkBasalt-$vkbasalt.tar.gz"
sha256sum --check --quiet - <<SUMS
d60a080b52e4a16e16d16a7d4b6405a32a3fe1b8ee0df65dc3685213ef0393e8  /tmp/nvibrant.whl
015b42dfc301724c0f8ac8de7658e36801a7a86463d91024bf173ee9ceec495f  /tmp/nvibrant-LICENSE
eb196ff446fa36ec0ca99c4406d753c1fa210afddeec5e7a76e1c2e74ed605e3  /tmp/vkBasalt.tar.gz
SUMS
unzip -q -o /tmp/nvibrant.whl 'nvibrant/resources/nvibrant-*' -d /tmp/nvibrant

# vkBasalt: just the lib, its Vulkan layer manifest gets written at install
# time with the user's path
tar -xzf /tmp/vkBasalt.tar.gz -C /tmp
meson setup /tmp/vkbasalt-build "/tmp/vkBasalt-$vkbasalt" --buildtype=release --prefix=/usr -Dwith_json=false
meson compile -C /tmp/vkbasalt-build

# extra files in the AppImage (bundle > linux > appimage > files)
files="\"/usr/bin/last1-panel-cli\": \"/work/target/release/last1-panel-cli\""
files+=", \"/usr/share/licenses/last1-panel/LICENSE\": \"/work/LICENSE\""
files+=", \"/usr/share/licenses/last1-panel/nvibrant-LICENSE\": \"/tmp/nvibrant-LICENSE\""
files+=", \"/usr/lib/last1-panel/vkbasalt/libvkbasalt.so\": \"/tmp/vkbasalt-build/src/libvkbasalt.so\""
files+=", \"/usr/share/licenses/last1-panel/vkBasalt-LICENSE\": \"/tmp/vkBasalt-$vkbasalt/LICENSE\""
files+=", \"/usr/share/licenses/last1-panel/vkBasalt-reshade-LICENSE\": \"/tmp/vkBasalt-$vkbasalt/src/reshade/LICENSE.md\""
# frame generation is built by CI on Arch (CMake and Vulkan headers are too
# old on Debian 12) and dropped in framegen-dist/, it's not there locally
if [ -f /work/framegen-dist/libVkLayer_last1_framegen.so ]; then
    files+=", \"/usr/lib/last1-panel/framegen/libVkLayer_last1_framegen.so\": \"/work/framegen-dist/libVkLayer_last1_framegen.so\""
    files+=", \"/usr/share/licenses/last1-panel/afmf-linux-LICENSE\": \"/work/framegen/LICENSE\""
    files+=", \"/usr/share/licenses/last1-panel/FidelityFX-LICENSE\": \"/work/framegen/shaders/fidelityfx/LICENSE.txt\""
    files+=", \"/usr/share/licenses/last1-panel/framegen-NOTICE.md\": \"/work/framegen/NOTICE.md\""
fi
for binary in /tmp/nvibrant/nvibrant/resources/nvibrant-*; do
    files+=", \"/usr/lib/last1-panel/nvibrant/${binary##*/}\": \"$binary\""
done

cat >/tmp/appimage.json <<JSON
{"bundle": {"active": true, "targets": ["appimage"], "linux": {"appimage": {"files": {$files}}}}}
JSON
bun run tauri build --config /tmp/appimage.json

appimage=(target/release/bundle/appimage/*.AppImage)
out="/out/Last1Panel_${VERSION}_amd64.AppImage"
install -D --mode 0755 "${appimage[0]}" "$out"
chown "${HOST_UID:-0}:${HOST_GID:-0}" "$out"
echo "AppImage $VERSION: ${out##*/} ($(du -h "$out" | cut -f1)), SHA-256 $(sha256sum "$out" | cut -d' ' -f1)"
