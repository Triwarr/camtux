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
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
key=$tmp/key
# minisign 2: Ubuntu's older one doesn't know the keys that it makes. (The
# checksum is of the file that its maker signed.)
curl -fsSL --retry 5 -o "$tmp/minisign.tar.gz" https://github.com/jedisct1/minisign/releases/download/2.0.1/minisign-2.0.1-linux.tar.gz
echo "a6e6f0eb5affcd13b730fcd04acc0537c9260ef03eee0b510af2c35255c4273d  $tmp/minisign.tar.gz" | sha256sum -c --quiet
tar -xzf "$tmp/minisign.tar.gz" -C "$tmp" 2>/dev/null
minisign=$tmp/minisign-linux/$(uname -m)/minisign
(umask 077; printf '%s\n' "$MINISIGN_KEY" > "$key")
"$minisign" -S -s "$key" -m "$sums" -x "$sums.minisig" -t "CamTux $version" </dev/null
# (made with the key that CamTux knows?)
"$minisign" -V -p "$pub" -m "$sums" -x "$sums.minisig"
