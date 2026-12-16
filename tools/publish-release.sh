#!/usr/bin/env bash
# Publishes a product version on Last1.fun from a GitHub Actions job
# (needs "id-token: write"). No secrets: the site checks the OIDC token
# GitHub signs (product repo and branch, see web/oidc.go).
#
#   tools/publish-release.sh <product> <version> download:<file>... content:<file>...
#
#   download: installer or package, downloaded from "My account"
#   content:  protected content, the app downloads it with its license
#
# Outside GitHub Actions (local CI, tools/ci-local.sh): set PUBLISH_TOKEN, a
# publish token the site only knows the hash of (PUBLISH_TOKEN_SHA256).
#
# SITE_URL: site address (https://last1.fun by default). Files bigger than
# PUBLISH_CHUNK_MIB MiB (90) go up in chunks, Cloudflare's proxy rejects
# uploads over 100 MB. The site restarts on every update (30 to 90 s of 502,
# 503), so each upload is retried 6 times, 15 s apart (re-publishing the same
# file is idempotent).
# PUBLISH_CRITICAL=1: critical version (serious fix, web/critical.go), older
# PCs install it without a click (X-Critical header).
# Keep this script identical to its copies in the other repos.
set -euo pipefail

product=${1:?missing product}
version=${2:?missing version}
shift 2
[ $# -gt 0 ] || { echo "nothing to publish" >&2; exit 2; }
site=${SITE_URL:-https://last1.fun}
site=${site%/}

if [ -z "${PUBLISH_TOKEN:-}" ] && [ -z "${ACTIONS_ID_TOKEN_REQUEST_URL:-}" ]; then
  echo "::error::No OIDC token: add \"permissions: id-token: write\" to the job (or set PUBLISH_TOKEN outside GitHub Actions)." >&2
  exit 1
fi

# fresh token for every request, they only live a few minutes
oidc() {
  if [ -n "${PUBLISH_TOKEN:-}" ]; then
    printf '%s' "$PUBLISH_TOKEN"
    return
  fi
  local token
  token=$(curl -fsS --retry 3 -H "Authorization: bearer $ACTIONS_ID_TOKEN_REQUEST_TOKEN" \
    "$ACTIONS_ID_TOKEN_REQUEST_URL&audience=$(jq -rn --arg a "$site" '$a|@uri')" | jq -r .value)
  echo "::add-mask::$token" >&2
  printf '%s' "$token"
}

# commit being published, saved with the version (the OIDC token has it too)
commit=${GITHUB_SHA:-$(git rev-parse HEAD 2>/dev/null || true)}
chunk_mib=${PUBLISH_CHUNK_MIB:-90}
chunk=$((chunk_mib * 1024 * 1024))
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

# put <url> <file> <sha256>: uploads a file or a chunk, prints the HTTP code
# (body goes to $work/response)
put() {
  curl -sS --http1.1 --retry 6 --retry-delay 15 --retry-all-errors --max-time 900 -o "$work/response" -w '%{http_code}' -X PUT \
    -H "Authorization: Bearer $(oidc)" -H "X-Commit-SHA: $commit" -H "X-Content-SHA256: $3" -H 'Content-Type: application/octet-stream' \
    --data-binary "@$2" "$1"
}

for entry in "$@"; do
  kind=${entry%%:*}
  file=${entry#*:}
  name=$(basename "$file")
  size=$(stat -c %s "$file")
  sum=$(sha256sum "$file" | cut -d' ' -f1)
  url="$site/api/publish/$product/$version/files/$name?kind=$kind"
  echo "uploading $name ($kind, $(du -h "$file" | cut -f1), sha256 $sum)"

  if [ "$size" -le "$chunk" ]; then
    code=$(put "$url" "$file" "$sum")
  else
    offset=0
    while [ "$offset" -lt "$size" ]; do
      dd if="$file" of="$work/part" bs=1M iflag=skip_bytes,count_bytes skip="$offset" count="$chunk" status=none
      code=$(put "$url&offset=$offset&total=$size" "$work/part" "$sum")
      case $code in
        201 | 202) offset=$((offset + $(stat -c %s "$work/part"))) ;;
        409) offset=$(jq -r .received "$work/response") ;; # chunk already there (lost the reply), pick up from there
        *) break ;;
      esac
      echo "  $((offset * 100 / size)) %"
    done
  fi

  cat "$work/response"
  echo
  [ "$code" = 201 ] || { echo "::error::$site rejected $name (HTTP $code)" >&2; exit 1; }
done

curl --fail-with-body -sS --retry 6 --retry-delay 15 --retry-all-errors --max-time 60 -X POST \
  -H "Authorization: Bearer $(oidc)" -H "X-Commit-SHA: $commit" -H "X-Critical: ${PUBLISH_CRITICAL:-0}" \
  "$site/api/publish/$product/$version/release" | jq .
echo "$product $version is live on $site"
