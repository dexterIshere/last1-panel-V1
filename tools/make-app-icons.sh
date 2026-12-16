#!/usr/bin/env bash
# Last1 Panel icons, all from one source: src-tauri/icons/source/icon.svg
# (same as go-to-linux's tools/make-app-icons.sh).
#
#   tools/make-app-icons.sh          drawing (icon.svg, square, shapes only)
#                                    -> the sizes in src-tauri/icons/ (window,
#                                    package, AppImage), core/assets/tray.png
#                                    (tray) and source/icon.png (1024 px preview)
#   tools/make-app-icons.sh --check  checks the shipped icons match what
#                                    icon.svg gives (writes nothing)
#
# Everything goes through "tauri icon" (resvg), pinned by bun.lock, so the
# same drawing gives the same bytes. Each size is rendered from the SVG, not
# scaled down from a big PNG: the drawing sits on a 64 unit grid and stays
# sharp at 16 and 32 px. Its colors are tokens from src/app.css
# (src-tauri/tests/design.rs). Needs bun, with "bun install" done.
set -euo pipefail

root=$(git rev-parse --show-toplevel)
icons="$root/src-tauri/icons"
mode=${1:-make}
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

tauri_icon() { (cd "$root" && bun x tauri icon "$@" >/dev/null 2>&1); }

# shipped sizes: 32, 64 (tray), 128, 256 (128@2x), 512 (icon.png: window,
# app menu) and 1024 (preview)
render() {
  tauri_icon "$icons/source/icon.svg" -o "$work/out" --png 32,64,128,256,512,1024
  mkdir -p "$work/final/source"
  cp "$work/out/32x32.png" "$work/final/32x32.png"
  cp "$work/out/128x128.png" "$work/final/128x128.png"
  cp "$work/out/256x256.png" "$work/final/128x128@2x.png"
  cp "$work/out/512x512.png" "$work/final/icon.png"
  cp "$work/out/1024x1024.png" "$work/final/source/icon.png"
  cp "$work/out/64x64.png" "$work/final/tray.png"
}

# square, no text and no external images (those render with the machine's
# fonts and files, so they'd differ from one PC to the next)
check_drawing() {
  python3 - "$icons/source/icon.svg" <<'PY'
import sys, xml.etree.ElementTree as ET
root = ET.parse(sys.argv[1]).getroot()
box = root.get("viewBox", "").replace(",", " ").split()
problems = []
if len(box) != 4 or box[2] != box[3]:
    problems.append("expected a square viewBox (like \"0 0 1024 1024\")")
for element in root.iter():
    tag = element.tag.rsplit("}", 1)[-1]
    if tag in ("text", "tspan", "image", "foreignObject", "style", "script"):
        problems.append(f"<{tag}> not allowed: shapes only (convert text to paths)")
    for name, value in element.attrib.items():
        if name.rsplit("}", 1)[-1] == "href" and not value.startswith("#"):
            problems.append(f"external link not allowed: {value}")
for problem in problems:
    print(f"icon.svg: {problem}", file=sys.stderr)
sys.exit(1 if problems else 0)
PY
}

# rendered file -> shipped file
targets() {
  for name in 32x32.png 128x128.png 128x128@2x.png icon.png; do echo "$name $icons/$name"; done
  echo "source/icon.png $icons/source/icon.png"
  echo "tray.png $root/core/assets/tray.png"
}

case "$mode" in
  make)
    check_drawing
    render
    targets | while read -r name target; do cp "$work/final/$name" "$target"; done
    echo "icons rebuilt from $icons/source/icon.svg"
    ;;
  --check)
    check_drawing
    render
    status=0
    while read -r name target; do
      if [ ! -f "$target" ] || ! cmp -s "$work/final/$name" "$target"; then
        echo "icon out of date: ${target#"$root/"} (tools/make-app-icons.sh)" >&2
        status=1
      fi
    done < <(targets)
    [ "$status" -eq 0 ] && echo "icons up to date (rendered from icon.svg)"
    exit "$status"
    ;;
  *) echo "usage: $0 [--check]" >&2; exit 2 ;;
esac
