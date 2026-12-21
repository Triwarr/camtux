#!/usr/bin/env bash
# Build CamTux and install it for the current user.
set -euo pipefail
cd "$(dirname "$0")"

for tool in cargo ffmpeg ffprobe; do
  command -v "$tool" >/dev/null || { echo "Missing '$tool'. On CachyOS/Arch: sudo pacman -S rust ffmpeg"; exit 1; }
done
if [ "${XDG_SESSION_TYPE:-}" = "wayland" ] && ! command -v gst-launch-1.0 >/dev/null; then
  echo "Note: Wayland screen recording needs GStreamer: sudo pacman -S gstreamer gst-plugins-base gst-plugin-pipewire"
fi

cargo build --release
install -Dm755 target/release/camtux "$HOME/.local/bin/camtux"
install -Dm644 assets/camtux.desktop "$HOME/.local/share/applications/camtux.desktop"
# use the full path so the menu entry works even if ~/.local/bin isn't on PATH
sed -i "s|^Exec=camtux|Exec=$HOME/.local/bin/camtux|" "$HOME/.local/share/applications/camtux.desktop"
# app icon in every size the menus and docks ask for (the old drawn
# scalable icon from before 0.8.2 is removed so it doesn't win)
for size in 64 128 256 512 1024; do
  install -Dm644 "assets/icons/camtux-$size.png" "$HOME/.local/share/icons/hicolor/${size}x${size}/apps/camtux.png"
done
rm -f "$HOME/.local/share/icons/hicolor/scalable/apps/camtux.svg"
# (a newer folder time tells icon caches to look again)
touch "$HOME/.local/share/icons/hicolor"
update-desktop-database "$HOME/.local/share/applications" 2>/dev/null || true
# emoji: Microsoft's open-source Fluent Emoji (MIT), pinned and checksummed
EMOJI_DIR="${XDG_DATA_HOME:-$HOME/.local/share}/camtux/emoji/fluent-modern"
if [ "$(ls "$EMOJI_DIR" 2>/dev/null | wc -l)" -lt 200 ] && command -v curl >/dev/null; then
  echo "=== downloading emoji (about 24 MB)"
  tmp="$(mktemp -d)"
  if curl -L --fail --proto =https -o "$tmp/e.tgz" "https://registry.npmjs.org/fluentui-emoji/-/fluentui-emoji-1.3.0.tgz" \
     && [ "$(sha256sum "$tmp/e.tgz" | cut -d' ' -f1)" = "ec892e607e854859b812c7d827801756adc19955b0ef56d4ae8afcddd19492c5" ]; then
    mkdir -p "$tmp/x" && tar xzf "$tmp/e.tgz" --strip-components=3 --no-same-owner -C "$tmp/x" package/icons/modern \
      && mkdir -p "$(dirname "$EMOJI_DIR")" && rm -rf "$EMOJI_DIR" && mv "$tmp/x" "$EMOJI_DIR" && echo "=== emoji installed"
  else
    echo "!!! emoji download failed (you can download them later from Annotate > Emoji)"
  fi
  rm -rf "$tmp"
fi
echo "Installed to ~/.local/bin/camtux — launch CamTux from your app menu or run 'camtux'."
