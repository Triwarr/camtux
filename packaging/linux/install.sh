#!/usr/bin/env bash
# Install CamTux from this release package.
#   ./install.sh            for your user (~/.local), no root needed
#   sudo ./install.sh --system   for everyone (/usr/local)
#   ./install.sh --uninstall     (add --system for a system install)
set -euo pipefail
cd "$(dirname "$0")"

system=0
uninstall=0
for a in "$@"; do
  case "$a" in
    --system) system=1 ;;
    --uninstall) uninstall=1 ;;
    -h|--help) sed -n '2,5p' "$0"; exit 0 ;;
    *) echo "unknown option: $a"; exit 1 ;;
  esac
done

if [ "$system" = 1 ]; then
  bin=/usr/local/bin; share=/usr/local/share
else
  bin="$HOME/.local/bin"; share="${XDG_DATA_HOME:-$HOME/.local/share}"
fi

if [ "$uninstall" = 1 ]; then
  rm -f "$bin/camtux" "$share/applications/camtux.desktop" "$share/mime/packages/camtux.xml"
  command -v update-mime-database >/dev/null && update-mime-database "$share/mime" 2>/dev/null || true
  for size in 64 128 256 512 1024; do rm -f "$share/icons/hicolor/${size}x${size}/apps/camtux.png"; done
  echo "CamTux removed (your recordings and projects are kept)."
  exit 0
fi

for tool in ffmpeg ffprobe; do
  command -v "$tool" >/dev/null || echo "Note: CamTux needs '$tool' (CachyOS/Arch: sudo pacman -S ffmpeg; Debian/Ubuntu: sudo apt install ffmpeg)."
done

install -Dm755 camtux "$bin/camtux"
install -Dm644 camtux.desktop "$share/applications/camtux.desktop"
sed -i "s|^Exec=camtux|Exec=$bin/camtux|" "$share/applications/camtux.desktop"
for size in 64 128 256 512 1024; do
  install -Dm644 "icons/camtux-$size.png" "$share/icons/hicolor/${size}x${size}/apps/camtux.png"
done
# .camtux projects open with CamTux
if [ -f camtux-mime.xml ]; then
  install -Dm644 camtux-mime.xml "$share/mime/packages/camtux.xml"
  command -v update-mime-database >/dev/null && update-mime-database "$share/mime" 2>/dev/null || true
fi
touch "$share/icons/hicolor" 2>/dev/null || true
command -v update-desktop-database >/dev/null && update-desktop-database "$share/applications" 2>/dev/null || true
echo "CamTux installed to $bin/camtux. Start it from your app menu or run 'camtux'."
echo "Emoji for callouts download on first use (Annotate > Emoji)."
