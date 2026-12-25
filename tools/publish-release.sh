#!/usr/bin/env bash
# Publishes a product version on Last1.fun: its files, then the release call.
# The site signs the release itself with the release key (go-to-linux
# docs/SECURITE.md, "Clé de publication"): no key here, only a publish token.
#
#   tools/publish-release.sh <product> <version> download:<file>... content:<file>...
#
#   download: installer or package, downloaded from "My account"
#   content:  protected content, the app downloads it with its license
#
# PUBLISH_TOKEN (required): publish token limited to this product (last1.fun
# /admin page, "Clés de publication", or "tools/dokploy.sh publish-token
# <product>" in go-to-linux); the site only knows its hash and only signs for a
# token of this product. Never printed.
#
# Before sending anything, the site says whether it will sign (GET .../signing):
# if not, nothing goes out. RELEASE_PUBLIC_KEY (optional, base64): the release
# public key PCs know; the site must sign with that one. Sent: the files, then
# their list (name, SHA-256) with the release call; the site re-reads them,
# checks they're all there and the version is newer than the live one, then
# signs.
#
# SITE_URL: site address (https://last1.fun by default). Files bigger than
# PUBLISH_CHUNK_MIB MiB (90) go up in chunks, Cloudflare's proxy rejects
# uploads over 100 MB. The site restarts on every update (30 to 90 s of 502,
# 503), so each upload is retried 6 times, 15 s apart (re-publishing the same
# file is idempotent).
# PUBLISH_CRITICAL=1: critical version (serious fix, web/critical.go), older
# PCs install it without a click (X-Critical header).
# Keep this script doing the same as its copies in the other repos.
set -euo pipefail

product=${1:?missing product}
version=${2:?missing version}
shift 2
[ $# -gt 0 ] || { echo "nothing to publish" >&2; exit 2; }
site=${SITE_URL:-https://last1.fun}
site=${site%/}

if [ -z "${PUBLISH_TOKEN:-}" ]; then
  echo "::error::No PUBLISH_TOKEN: publish token limited to $product (last1.fun /admin page)." >&2
  exit 1
fi
# header goes through a file descriptor: the token never shows up in a
# command line
auth() { printf 'Authorization: Bearer %s\n' "$PUBLISH_TOKEN"; }

# commit being published, saved with the version
commit=${GITHUB_SHA:-$(git rev-parse HEAD 2>/dev/null || true)}
chunk_mib=${PUBLISH_CHUNK_MIB:-90}
chunk=$((chunk_mib * 1024 * 1024))
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

# Will the site sign this release for this token? If not, nothing goes out.
code=$(curl -sS --http1.1 --retry 6 --retry-delay 15 --retry-connrefused --max-time 60 -o "$work/response" -w '%{http_code}' \
  -H @<(auth) "$site/api/publish/$product/signing") || code=000
if [ "$code" != 200 ]; then
  echo "::error::$site won't sign $product (HTTP $code): $(jq -r '.error // empty' "$work/response" 2>/dev/null) Nothing sent." >&2
  exit 1
fi
if [ -n "${RELEASE_PUBLIC_KEY:-}" ] && [ "$(jq -r .publicKey "$work/response")" != "$RELEASE_PUBLIC_KEY" ]; then
  echo "::error::$site signs with another key than the PCs' one ($RELEASE_PUBLIC_KEY): nothing sent." >&2
  exit 1
fi

# file list (name, SHA-256), sent with the release call
announced='[]'
for entry in "$@"; do
  file=${entry#*:}
  [ -f "$file" ] || { echo "::error::file not found: $file" >&2; exit 1; }
  announced=$(jq -c --arg name "$(basename "$file")" --arg sha256 "$(sha256sum "$file" | cut -d' ' -f1)" \
    '. + [{name: $name, sha256: $sha256}]' <<<"$announced")
done
jq -nc --argjson files "$announced" '{files: ($files | sort_by(.name))}' >"$work/list.json"

# put <url> <file> <sha256>: uploads a file or a chunk, prints the HTTP code
# (body goes to $work/response)
put() {
  curl -sS --http1.1 --retry 6 --retry-delay 15 --retry-all-errors --max-time 900 -o "$work/response" -w '%{http_code}' -X PUT \
    -H @<(auth) -H "X-Commit-SHA: $commit" -H "X-Content-SHA256: $3" -H 'Content-Type: application/octet-stream' \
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
        409)
          # chunk already there (lost the reply): pick up from the size the site
          # gives. Without it, it's a refusal: its error is shown below.
          received=$(jq -r '.received | numbers' "$work/response" 2>/dev/null) || received=''
          [[ $received =~ ^[0-9]+$ ]] || break
          offset=$received
          ;;
        *) break ;;
      esac
      echo "  $((offset * 100 / size)) %"
    done
  fi

  cat "$work/response"
  echo
  if [ "$code" != 201 ]; then
    echo "::error::$site rejected $name (HTTP $code): $(jq -r '.error // empty' "$work/response" 2>/dev/null)" >&2
    exit 1
  fi
done

if ! curl --fail-with-body -sS --http1.1 --retry 6 --retry-delay 15 --retry-all-errors --max-time 900 -X POST \
  -H @<(auth) -H "X-Commit-SHA: $commit" -H "X-Critical: ${PUBLISH_CRITICAL:-0}" \
  -H 'Content-Type: application/json' --data-binary "@$work/list.json" \
  "$site/api/publish/$product/$version/release" >"$work/response"; then
  echo "::error::$site refused to release $product $version: $(jq -r '.error // empty' "$work/response" 2>/dev/null)" >&2
  exit 1
fi
jq . "$work/response"
if ! jq -e '.signed == true' "$work/response" >/dev/null; then
  echo "::error::$product $version isn't signed by $site: PCs would refuse it." >&2
  exit 1
fi
echo "$product $version is live on $site, signed"
