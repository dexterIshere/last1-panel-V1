#!/usr/bin/env bash
# Opens the AppImage like a player who just downloaded it, before it can be
# published (test container of the Dockerfile, started by make.sh): it unpacks,
# the games tool answers, it installs into a new home folder, it replaces an
# older version, and its window shows Last1 Panel. Anything off stops the CI.
#   $1  version, for /out/Last1Panel_$1_amd64.AppImage
set -euo pipefail

version=${1:?missing version}
appimage=/out/Last1Panel_${version}_amd64.AppImage
runtime=/usr/local/share/appimage-runtime-x86_64
step() { echo "== $*"; }
fail() { echo "::error::AppImage $version: $*" >&2; exit 1; }

work=$(mktemp -d)
cd "$work"
export XDG_RUNTIME_DIR=$work/run LANG=C.UTF-8
mkdir -m 0700 run
# no FUSE in a container: the launcher unpacks everything, then runs it
export APPIMAGE_EXTRACT_AND_RUN=1

# new home folder, same defaults as a new account
new_home() {
    export HOME=$work/$1
    mkdir -m 0700 "$HOME"
}

# the games tool answers as this version (needs nothing from the AppImage)
tool_answers() {
    "$1" diagnostic --json >answer.json 2>answer.log || fail "$1 doesn't run: $(cat answer.log)"
    grep -qF "$version" answer.json || fail "$1 isn't $version"
    "$1" run true || fail "$1 doesn't start a game"
}

# everything src-tauri/src/install.rs sets up is in $HOME
installed() {
    local bin=$HOME/.local/bin lib=$HOME/.local/lib/last1-panel share=$HOME/.local/share file
    cmp "$appimage" "$bin/last1-panel" || fail "not copied to ~/.local/bin"
    [ "$(cat "$lib/version")" = "$version" ] || fail "installed as another version"
    grep -qxF "Exec=\"$bin/last1-panel\"" "$share/applications/last1-panel.desktop" || fail "not in the menu"
    for file in "$bin/last1-panel" "$bin/last1-panel-cli" "$lib/last1-panel-cli" "$lib"/nvibrant/nvibrant-*; do
        [ -x "$file" ] || fail "missing or can't run: $file"
    done
    for file in "$lib/vkbasalt/libvkbasalt.so" "$share/icons/hicolor/512x512/apps/last1-panel.png" \
        "$HOME/.config/systemd/user/default.target.wants/last1-panel-apply.service"; do
        [ -s "$file" ] || fail "missing: $file"
    done
    tool_answers "$bin/last1-panel-cli"
}

step "launcher"
cmp --bytes="$(stat -c %s "$runtime")" "$runtime" "$appimage" || fail "doesn't start with the checked launcher"

step "unpacks"
"$appimage" --appimage-extract >/dev/null || fail "doesn't unpack"
for line in "Name=Last1 Panel" "Icon=last1-panel" "Exec=last1-panel" "X-AppImage-Version=$version"; do
    grep -qxF "$line" squashfs-root/*.desktop || fail "menu entry without $line"
done
cmp squashfs-root/.DirIcon squashfs-root/usr/share/icons/hicolor/512x512/apps/last1-panel.png || fail "not its icon"
tool_answers squashfs-root/usr/bin/last1-panel-cli
rm -rf squashfs-root

step "installs"
new_home first
"$appimage" --integrate || fail "doesn't install"
installed

step "replaces an older version, the way the update does it (core/src/update.rs)"
echo 0.0.1.r1 >"$HOME/.local/lib/last1-panel/version"
echo old >"$HOME/.local/bin/last1-panel"
echo old >"$HOME/.local/lib/last1-panel/last1-panel-cli"
mkdir -m 0700 unpacked
TMPDIR=$work/unpacked "$appimage" --integrate || fail "doesn't update"
installed
rm -rf unpacked

step "window"
new_home second
cat >session.sh <<'SESSION'
"$1" >window.log 2>&1 &
app=$!
colors=0
for ((second = 1; second <= 90; second++)); do
    sleep 1
    kill -0 "$app" 2>/dev/null || { echo "it closed by itself" >&2; exit 1; }
    xwd -silent -name "Last1 Panel" -out window.xwd 2>/dev/null || continue
    # colors among the pixels, after the header and its color table: 1 for a
    # blank page, over 200 for the real one (text, icons, logo)
    read -r -d '' -a header < <(od -An -v --endian=big -tu4 -w100 -N100 window.xwd) || true
    colors=$(tail -c "+$((header[0] + header[19] * 12 + 1))" window.xwd | od -An -v -tx4 -w4 | sort -u | wc -l)
    [ "$colors" -gt 100 ] || continue
    # it installs itself in the background, this file comes last
    [ -s "$HOME/.local/lib/last1-panel/version" ] || continue
    echo "up and installed after $second s, $colors colors"
    kill "$app"
    exit 0
done
echo "no window, a blank one ($colors colors), or it didn't install" >&2
kill "$app"
exit 1
SESSION
xvfb-run --auto-servernum --server-args="-screen 0 1280x800x24" \
    dbus-run-session -- bash session.sh "$appimage" || { cat window.log >&2; fail "its window doesn't open"; }
installed

echo "AppImage $version: opens and installs"
