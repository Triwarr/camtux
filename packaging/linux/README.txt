CamTux for Linux
================

Release package (camtux-VERSION-linux-x86_64.tar.gz)
  Unpack it and run ./install.sh to install CamTux for your user
  (or sudo ./install.sh --system for everyone). ./install.sh --uninstall removes it.

Portable package (CamTux-VERSION-x86_64.AppImage)
  Make it executable and run it, from anywhere, nothing to install:
    chmod +x CamTux-*.AppImage && ./CamTux-*.AppImage

Both need ffmpeg (CachyOS/Arch: sudo pacman -S ffmpeg) and, for sound,
PulseAudio's programs parec and pactl, which also work with PipeWire and are
there on most desktops (Arch: libpulse, Debian/Ubuntu: pulseaudio-utils). Screen recording on
Wayland also needs GStreamer with the PipeWire plugin:
  sudo pacman -S gstreamer gst-plugins-base gst-plugin-pipewire

Project page: https://github.com/Triwarr/camtux

Licence: GNU General Public License v3 or later (see LICENSE).
