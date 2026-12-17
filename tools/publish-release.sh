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
#
# Release key (go-to-linux docs/SECURITE.md, "Clé de publication"): the
# release (name and SHA-256 of every file) is signed with the publisher's
# Ed25519 private key, never on the server, and the signature goes with the
# release call (X-Release-Signature header): PCs refuse any release without
# it. Key from LAST1_RELEASE_KEY (base64 of the PEM, one line: pipeline
# secret) or LAST1_RELEASE_KEY_FILE (~/.config/last1/release-key by default,
# PEM); without it nothing is sent. Never printed nor passed as an argument.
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

# Release signature, before anything is sent: no key, nothing goes out.
b64url() { openssl base64 -A | tr '+/' '-_' | tr -d '='; }
key_file=${LAST1_RELEASE_KEY_FILE:-$HOME/.config/last1/release-key}
if [ -n "${LAST1_RELEASE_KEY:-}" ]; then
  key_file=$work/release-key
  # printf is a bash builtin: the key never shows up in a command line
  (umask 077 && printf '%s' "$LAST1_RELEASE_KEY" | base64 -d >"$key_file" 2>/dev/null) || {
    echo "::error::LAST1_RELEASE_KEY unreadable: base64 of a PEM private key expected." >&2
    exit 1
  }
elif [ ! -s "$key_file" ]; then
  echo "::error::No release key (LAST1_RELEASE_KEY, or $key_file): nothing published." >&2
  exit 1
fi
signed='[]'
for entry in "$@"; do
  file=${entry#*:}
  [ -f "$file" ] || { echo "::error::file not found: $file" >&2; exit 1; }
  signed=$(jq -c --arg name "$(basename "$file")" --arg sha256 "$(sha256sum "$file" | cut -d' ' -f1)" \
    '. + [{name: $name, sha256: $sha256}]' <<<"$signed")
done
jq -ncj --arg prd "$product" --arg rel "$version" --argjson files "$signed" \
  '{typ: "release", v: 1, prd: $prd, rel: $rel, files: ($files | sort_by(.name))}' >"$work/release.json"
if ! signature=$(openssl pkeyutl -sign -inkey "$key_file" -rawin -in "$work/release.json" 2>/dev/null | b64url) ||
  [ -z "$signature" ]; then
  echo "::error::Signing with the release key failed ($key_file): Ed25519 PEM private key expected." >&2
  exit 1
fi
rm -f "$work/release-key"
release_signature="$(b64url <"$work/release.json").$signature"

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
  -H "X-Release-Signature: $release_signature" \
  "$site/api/publish/$product/$version/release" | jq .
echo "$product $version is live on $site"
