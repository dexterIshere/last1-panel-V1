#!/bin/sh
# Hyprland options and their types (core/src/display/hypr_options.rs), pulled
# from src/config/values/ConfigValues.cpp in the Hyprland sources:
#   tools/hypr-options.sh <hyprland source dir> <commit>
set -eu

src=$1/src/config/values/ConfigValues.cpp
commit=$2
out=$(dirname "$0")/../core/src/display/hypr_options.rs

{
  echo "//! Hyprland options and their types, so values get written right in Lua"
  echo "//! (hypr_convert.rs). Built by tools/hypr-options.sh from Hyprland's"
  echo "//! src/config/values/ConfigValues.cpp ($commit), don't edit by hand."
  echo
  echo "#[derive(Debug, Clone, Copy, PartialEq, Eq)]"
  echo "pub enum Kind {"
  echo "    Bool,"
  echo "    Int,"
  echo "    Float,"
  echo "    String,"
  echo "    Color,"
  echo "    Gradient,"
  echo "    CssGap,"
  echo "    Vec2,"
  echo "    FontWeight,"
  echo "}"
  echo
  echo "pub const OPTIONS: &[(&str, Kind)] = &["
  grep -o 'MS<[A-Za-z0-9]*>("[^"]*"' "$src" | sed 's/MS<\([A-Za-z0-9]*\)>("\(.*\)"/    ("\2", Kind::\1),/'
  echo "];"
} > "$out"

echo "$(grep -c 'Kind::' "$out") options -> $out"
