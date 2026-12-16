#!/usr/bin/env bash
# Release notes, straight from git: one line per commit on main (500 max,
# newest first), "<7 char commit>\t<fr>\t<en>", or just the commit if players
# won't see anything. Notes are the "Joueurs:" and "Players:" lines at the end
# of the message, several per commit joined with \x1e.
# Same format as go-to-linux. Prints to stdout: the build saves it as
# release-notes.tsv and core/build.rs embeds it.
set -euo pipefail

git rev-list --first-parent -n 500 HEAD | while read -r commit; do
  # scan the whole message, not just git's trailer block: a blank line in
  # the wrong spot kicks them out of the trailers
  body=$(git log -1 --format=%B "$commit")
  fr=$(printf '%s\n' "$body" | sed -n 's/^Joueurs: *//p' | paste -sd $'\x1e' -)
  en=$(printf '%s\n' "$body" | sed -n 's/^Players: *//p' | paste -sd $'\x1e' -)

  if [ -n "$fr" ] || [ -n "$en" ]; then
    printf '%s\t%s\t%s\n' "${commit:0:7}" "$fr" "$en"
  else
    printf '%s\n' "${commit:0:7}"
  fi
done
