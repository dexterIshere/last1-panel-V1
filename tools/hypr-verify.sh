#!/bin/sh
# Converts Hyprland configs to Lua (last1-panel-cli hypr-convert) and has the
# real Hyprland read them (--verify-config): real-world configs, go-to-linux's
# Signal desktop, the Hyprland 0.56 example and KooL's dots. Fails if Hyprland
# rejects a conversion.
#   tools/hypr-verify.sh <last1-panel-cli> <work dir>
set -u

cli=$1
work=$2
mkdir -p "$work"

# Hyprland won't run as root, use a separate account if needed
if [ "$(id -u)" = 0 ]; then
  id hyprverify >/dev/null 2>&1 || useradd -m hyprverify
  run_as() { runuser -u hyprverify -- env XDG_RUNTIME_DIR="$work/run" "$@"; }
else
  run_as() { env XDG_RUNTIME_DIR="$work/run" "$@"; }
fi
mkdir -p "$work/run"
Hyprland --version | head -n 1

# configs: one dir per name, each with a hyprland.conf
cp -r tests/hyprland/signal "$work/signal"
mkdir -p "$work/hypr056"
# last example still in hyprlang is 0.54 (0.55 and 0.56 ship it in Lua)
curl -fsSL https://raw.githubusercontent.com/hyprwm/Hyprland/v0.54.3/example/hyprland.conf -o "$work/hypr056/hyprland.conf"
# KooL's dots (JaKooLit/Hyprland-Dots), main on 2026-12-27. Pinned: publishing
# waits for this job, and their next commit must not be able to stop or change
# it. No network: "no hyprland.conf" warning below, the other configs still count
kool_commit=c093e836764d62346390ba307c9163ca11d0229b
git init --quiet "$work/kool-src" \
  && git -C "$work/kool-src" fetch --quiet --depth 1 https://github.com/JaKooLit/Hyprland-Dots.git "$kool_commit" \
  && git -C "$work/kool-src" -c advice.detachedHead=false checkout --quiet FETCH_HEAD \
  && cp -r "$work/kool-src/config/hypr" "$work/kool"

failed=0
for name in signal hypr056 kool; do
  conf="$work/$name/hyprland.conf"
  [ -f "$conf" ] || { echo "::warning::$name: no hyprland.conf"; continue; }
  out="$work/$name/hyprland.lua"

  # the dots' "source = ~/..." lines point to ~/.config/hypr
  HOME="$work/home-$name" && mkdir -p "$HOME/.config" && ln -sfn "$work/$name" "$HOME/.config/hypr"
  [ "$(id -u)" = 0 ] && chown -R hyprverify "$work/run" && chmod 700 "$work/run" && chmod -R a+rwX "$work"

  # same as on the player's PC: Hyprland reads the conversion and unknown
  # keys get dropped (last1-panel-cli hypr-convert --verify)
  run_as HOME="$HOME" "$cli" hypr-convert --verify "$conf" "$out" 2> "$work/$name.log"
  echo "== $name: $(grep -c '^non repris' "$work/$name.log") lines dropped, $(grep -c '^changé' "$work/$name.log") changes"
  sed 's/^/   /' "$work/$name.log" | head -n 40

  result=$(run_as HOME="$HOME" Hyprland --verify-config -c "$out" 2>&1)
  status=$?
  echo "$result" | tail -n 25 | sed 's/^/   | /'
  if [ $status -ne 0 ] || ! echo "$result" | grep -q "config ok"; then
    echo "::error::$name: Hyprland rejects the conversion"
    failed=1
  fi
done

# go-to-linux's Signal desktop written in Lua (copy of go-to-linux's
# linux/desktop/hypr): read as is, with its gtl-machine.conf and monitors.conf
lua="$work/signal-lua"
cp -r tests/hyprland/signal-lua "$lua"
HOME="$work/home-signal-lua" && mkdir -p "$HOME/.config" && ln -sfn "$lua" "$HOME/.config/hypr"
sed -i "s|/usr/local/share/gtl/desktop/hypr/signal.lua|$lua/signal.lua|" "$lua/hyprland.lua"
[ "$(id -u)" = 0 ] && chown -R hyprverify "$work/run" && chmod 700 "$work/run" && chmod -R a+rwX "$work"

result=$(run_as HOME="$HOME" Hyprland --verify-config -c "$lua/hyprland.lua" 2>&1)
status=$?
echo "== signal-lua (go-to-linux, hand-written Lua)"
echo "$result" | sed 's/^/   | /'
if [ $status -ne 0 ] || ! echo "$result" | grep -q "config ok" || echo "$result" | grep -q "go-to-linux, "; then
  echo "::error::signal-lua: Hyprland rejects the Signal desktop in Lua"
  failed=1
fi

exit $failed
