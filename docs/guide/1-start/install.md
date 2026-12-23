[User guide](../README.md) › [Getting started](README.md)

# Install CamTux

Get the newest version from the [**download page**](https://github.com/Triwarr/camtux/releases/latest).

## Windows 10 and 11

1. Download `CamTux-…-windows-x64-setup.exe` and open it.
2. Windows may say **"Windows protected your PC"**. That is because CamTux has no paid certificate. Click **More info**, then **Run anyway**.
3. Follow the installer. Everything CamTux needs is included.

Rather not install anything? Take the `portable.zip`, unzip it, and start `camtux.exe`.

## Linux

1. CamTux uses the ffmpeg of your system:
   - CachyOS, Arch: `sudo pacman -S ffmpeg gstreamer gst-plugins-base gst-plugin-pipewire`
   - Ubuntu, Debian: `sudo apt install ffmpeg gstreamer1.0-tools gstreamer1.0-plugins-base gstreamer1.0-pipewire pulseaudio-utils`
2. Download `camtux-…-linux-x86_64.tar.gz`, unpack it, and run `./install.sh` in that folder.
3. Start CamTux from your app menu.

Rather not install anything? Take the `.AppImage`, make it executable (`chmod +x`), and start it.

## Mac (beta)

1. Download `CamTux-…-macos.dmg`, open it, and drag CamTux to **Applications**.
2. The first time, macOS says it can't check CamTux. Click **Done**, open **System Settings › Privacy & Security**, scroll down, and choose **Open Anyway**.
3. The first time you record, switch CamTux on under **Screen & System Audio Recording** in the same place. Then close CamTux and open it again.

## Updates

CamTux looks for a new version when it starts, and asks before it installs anything. To look now: **Help › Look for updates**.

---
[All topics](../README.md) &nbsp;·&nbsp; [Your first video in 5 minutes](../1-start/first-video.md) →
