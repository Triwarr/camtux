#!/usr/bin/env bash
# Make the key that CamTux's releases are signed with. The owner of the
# repository runs this once, on their own computer. The private key stays with
# them (and in GitHub's secrets, where nobody can read it); the public one
# goes into CamTux.
set -euo pipefail
cd "$(dirname "$0")/.."
repo=Triwarr/camtux
dir="${XDG_CONFIG_HOME:-$HOME/.config}/camtux-signing"
key=$dir/camtux-release.key
pub=$dir/camtux-release.pub

if ! command -v minisign >/dev/null; then
  echo "This needs minisign. Install it, then run this again:"
  echo "  sudo pacman -S minisign        (Debian, Ubuntu: sudo apt install minisign)"
  exit 1
fi
mkdir -p "$dir"
chmod 700 "$dir"
if [ -f "$key" ]; then
  echo "You have a key already: it is used again."
else
  minisign -G -W -p "$pub" -s "$key" >/dev/null
  chmod 600 "$key"
  echo "Your key was made: $key"
fi

page=https://github.com/$repo/settings/secrets/actions/new
if command -v wl-copy >/dev/null && [ -n "${WAYLAND_DISPLAY:-}" ]; then
  wl-copy < "$key"
  how="it is on your clipboard, paste it there"
elif command -v xclip >/dev/null && [ -n "${DISPLAY:-}" ]; then
  xclip -selection clipboard < "$key"
  how="it is on your clipboard, paste it there"
else
  how="show it with  cat $key  and copy both lines there"
fi
xdg-open "$page" >/dev/null 2>&1 || true
echo
echo "Now give it to GitHub, on the page that opens ($page)."
echo "(Page not found? Sign in to GitHub as the owner of $repo first.)"
echo "  Name:    MINISIGN_KEY"
echo "  Secret:  $how"
read -rp "Press Enter when GitHub has saved it. "

cp "$pub" assets/update.pub
echo
echo "The public key is in assets/update.pub now. Commit and push that file; from the"
echo "next release on, CamTux only takes updates that are signed with your key."
echo "Keep a copy of $key somewhere safe (a USB stick, a password manager)."
echo "If it gets lost, people have to download the release after that by hand, once."
