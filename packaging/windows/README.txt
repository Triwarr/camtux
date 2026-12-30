CamTux for Windows
==================

CamTux records your screen (with microphone, system audio and webcam) and
edits video and audio on a multi-track timeline.

Installer (CamTux-VERSION-windows-x64-setup.exe)
  Installs CamTux for your user (no administrator rights), with a Start menu
  entry. Remove it from Settings > Apps.

Portable (CamTux-VERSION-windows-x64-portable.zip)
  Unzip anywhere (a USB stick works) and run camtux.exe. Nothing is
  installed; your settings and recordings go to your user folders.

"Windows protected your PC"
  CamTux isn't signed with a paid certificate, so SmartScreen doesn't know
  it. Choose "More info", then "Run anyway".

If CamTux doesn't start or closes by itself, what went wrong is in
%LOCALAPPDATA%\camtux\crash.log. Please send it with a report on
https://github.com/Triwarr/camtux/issues

ffmpeg.exe, ffprobe.exe and ffplay.exe are FFmpeg (https://ffmpeg.org),
GPL licensed, from the BtbN FFmpeg builds
(https://github.com/BtbN/FFmpeg-Builds). See FFMPEG-LICENSE.txt. CamTux runs
them as separate programs; CamTux itself is licensed under the GNU General Public
License v3 or later (LICENSE.txt).

Auto captions: "Get auto captions" in Annotate downloads what they need, once
(whisper.cpp, MIT licensed: https://github.com/ggml-org/whisper.cpp).

Project page: https://github.com/Triwarr/camtux
