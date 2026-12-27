#!/usr/bin/env bash
# Every commit on main is mine: my name, English, and the only trailers are the
# release notes (Joueurs, Players, Critique). Anything else and CI stops here,
# so nothing gets published.
set -euo pipefail

me='theskar.company@gmail.com'
# the repo's very first commit, made on github.com
first='99083525+dexterIshere@users.noreply.github.com'
bad=0

while IFS=$'\t' read -r commit author committer; do
  case "$author" in "$me" | "$first") ;; *)
    echo "::error::$commit: authored by $author, should be $me"
    bad=1
  esac
  case "$committer" in "$me" | "$first" | noreply@github.com) ;; *)
    echo "::error::$commit: committed by $committer, should be $me"
    bad=1
  esac

  # trailers other than release notes (co-authors, sessions, sign-offs...)
  extra=$(git log -1 --format='%(trailers:only,unfold)' "$commit" \
    | grep -viE '^(Joueurs|Players|Critique):' | grep -v '^$' || true)
  if [ -n "$extra" ]; then
    echo "::error::$commit: trailer that doesn't belong here: ${extra%%$'\n'*}"
    bad=1
  fi
done < <(git log --format=$'%h\t%ae\t%ce' HEAD)

exit "$bad"
