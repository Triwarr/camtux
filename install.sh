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
install -Dm644 assets/camtux.svg "$HOME/.local/share/icons/hicolor/scalable/apps/camtux.svg"
update-desktop-database "$HOME/.local/share/applications" 2>/dev/null || true
echo "Installed to ~/.local/bin/camtux — launch CamTux from your app menu or run 'camtux'."
