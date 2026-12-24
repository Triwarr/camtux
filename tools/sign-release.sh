#!/usr/bin/env bash
# Sign a release's list of checksums: tools/sign-release.sh SHA256SUMS.txt 1.2.3
# The key comes from the environment (GitHub's secret MINISIGN_KEY). As long as
# assets/update.pub has no key in it, there is nothing to do.
set -euo pipefail
sums=$1 version=$2
pub=$(dirname "$0")/../assets/update.pub
if ! grep -qv '^untrusted comment' "$pub"; then
  echo "No key for signed updates yet (see tools/signing-key.sh)"
  exit 0
fi
if [ -z "${MINISIGN_KEY:-}" ]; then
  echo "::error::assets/update.pub has a key, but the secret MINISIGN_KEY isn't there: nobody could update to this release. Run tools/signing-key.sh, or add the secret by hand."
  exit 1
fi
[ "${3:-}" = check ] && exit 0
command -v minisign >/dev/null || { sudo apt-get update -qq; sudo apt-get install -y -qq minisign >/dev/null; }
key=$(mktemp)
trap 'rm -f "$key"' EXIT
printf '%s\n' "$MINISIGN_KEY" > "$key"
minisign -S -s "$key" -m "$sums" -t "CamTux $version" </dev/null
# (made with the key that CamTux knows?)
minisign -V -p "$pub" -m "$sums"
