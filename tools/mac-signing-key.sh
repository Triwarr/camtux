#!/usr/bin/env bash
# Make the certificate that CamTux for the Mac is signed with. The owner of the
# repository runs this once, on their own computer (no Mac needed, and it costs
# nothing). macOS then sees every version as the same program, and doesn't ask
# for the permission to record the screen after each update. The certificate
# stays with them, and in GitHub's secrets, where nobody can read it.
#
# (It isn't one from Apple: the first start still needs "Open Anyway".)
set -euo pipefail
repo=Triwarr/camtux
dir="${XDG_CONFIG_HOME:-$HOME/.config}/camtux-signing"
p12=$dir/camtux-mac.p12
pass=$dir/camtux-mac.password
command -v openssl >/dev/null || { echo "This needs openssl (sudo pacman -S openssl)."; exit 1; }
mkdir -p "$dir"
chmod 700 "$dir"
if [ -f "$p12" ] && [ -f "$pass" ]; then
  echo "You have a certificate already: it is used again."
else
  t=$(mktemp -d)
  trap 'rm -rf "$t"' EXIT
  umask 077
  openssl rand -hex 20 > "$pass"
  openssl req -x509 -newkey rsa:3072 -sha256 -days 10950 -nodes -keyout "$t/key.pem" -out "$t/cert.pem" \
    -subj "/CN=CamTux Signing/O=Triwar Design" -addext "basicConstraints=critical,CA:false" \
    -addext "keyUsage=critical,digitalSignature" -addext "extendedKeyUsage=critical,codeSigning" 2>/dev/null
  # (the older kind of encryption is the one a Mac can read)
  openssl pkcs12 -export -legacy -name "CamTux Signing" -keypbe PBE-SHA1-3DES -certpbe PBE-SHA1-3DES -macalg sha1 \
    -inkey "$t/key.pem" -in "$t/cert.pem" -out "$p12" -passout "file:$pass"
  echo "Your certificate was made: $p12"
fi
[ "${1:-}" = --only-make ] && exit 0

page=https://github.com/$repo/settings/secrets/actions/new
clip() {
  if command -v wl-copy >/dev/null && [ -n "${WAYLAND_DISPLAY:-}" ]; then wl-copy
  elif command -v xclip >/dev/null && [ -n "${DISPLAY:-}" ]; then xclip -selection clipboard
  else cat > "$dir/copy-this.txt"; echo "  (copy it from $dir/copy-this.txt)"; fi
}
give() {
  echo
  echo "$1 of 2, on the page that opens ($page):"
  echo "  Name:    $2"
  echo "  Secret:  it is on your clipboard, paste it there"
  xdg-open "$page" >/dev/null 2>&1 || true
  read -rp "Press Enter when GitHub has saved it. "
}
base64 -w0 "$p12" | clip
give 1 MAC_SIGN_P12
tr -d '\n' < "$pass" | clip
give 2 MAC_SIGN_PASSWORD
rm -f "$dir/copy-this.txt"
echo
echo "Done: the next version for the Mac is signed with it. Keep a copy of $dir"
echo "somewhere safe. If it gets lost, people have to give the permission once more."
