#!/usr/bin/env bash
# Everything the CI takes from someone else is pinned to its exact content: an
# action by its commit (with its version in a comment), a container image by
# its digest, a git repository by the commit fetched ("git clone" takes whatever
# is there today). A tag can be moved to something else overnight, and every
# push to main publishes. Lists what isn't pinned and fails.
#   tools/check-pins.sh [checkout]
set -euo pipefail
cd "${1:-$(dirname "$0")/..}"

workflows=(.github/workflows/*.y*ml)
dockerfiles=(packaging/*/Dockerfile*)
loose=''
check() { # <what it is> <lines that name one> <the pinned ones among them> <file>...
    local kind=$1 named=$2 pinned=$3 found
    shift 3
    found=$(grep -nHE "$named" "$@" | grep -vE "$pinned" || true)
    [ -z "$found" ] || loose+="$kind:"$'\n'"$found"$'\n'
}

check "action without its commit and version" "^[^#]*\buses['\"]?[[:space:]]*:" \
    'uses: [A-Za-z0-9._/-]+@[0-9a-f]{40} # v[0-9][0-9.]*$' "${workflows[@]}"
check "container image without its digest" "^[^#]*\b(container|image)['\"]?[[:space:]]*:" \
    '(container|image): [A-Za-z0-9._/:-]+@sha256:[0-9a-f]{64}$' "${workflows[@]}"
# "FROM <stage of the same file>" has nothing to pin
stages=$(sed -nE 's/^FROM .* AS ([a-z]+)$/\1/p' "${dockerfiles[@]}" | paste -sd '|')
check "base image without its digest" '^[[:space:]]*[Ff][Rr][Oo][Mm][[:space:]]' \
    "FROM ([A-Za-z0-9._/:-]+@sha256:[0-9a-f]{64}|(${stages:-none}))( AS [a-z]+)?\$" "${dockerfiles[@]}"
check "git repository without its commit" '^[^#]*\bgit[[:space:]]+([^|&;]*[[:space:]])?clone\b' '^$' \
    "${workflows[@]}" "${dockerfiles[@]}" tools/*.sh packaging/*/*.sh

if [ -n "$loose" ]; then
    printf '::error::not pinned to its exact content\n%s' "$loose" >&2
    exit 1
fi
echo "actions, images and repositories: all pinned"
