<p align="center">
  <img src="docs/header/camtux.gif" width="100%" alt="CamTux in 22 seconds, shown on its own timeline: record, edit, explain, animate, clean up, caption, export">
</p>

<h1 align="center">CamTux</h1>

<p align="center">
  <b>Screen recorder and video editor for Linux, Windows and Mac</b><br>
  Record your screen, edit on a multi-track timeline, export. Written in Rust.
</p>

<p align="center">
  <a href="https://github.com/Triwarr/camtux/actions/workflows/ci.yml"><img src="https://github.com/Triwarr/camtux/actions/workflows/ci.yml/badge.svg" alt="CI"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-GPLv3-blue.svg" alt="GNU GPL v3 licence"></a>
  <img src="https://img.shields.io/badge/platform-Linux%20%7C%20Windows%20%7C%20macOS%20(beta)-informational.svg" alt="Linux, Windows and macOS (beta)">
  <a href="https://github.com/Triwarr/camtux/releases/latest"><img src="https://img.shields.io/github/v/release/Triwarr/camtux?label=download" alt="Latest release"></a>
</p>

CamTux follows Camtasia's workflow (record → edit → export), but it is an independent
clean-room implementation: no code, assets or branding from TechSmith or any other editor.

![The CamTux editor: tool rail and panels on the left, preview in the centre, properties on the right, timeline along the bottom](docs/screenshot.png)

> **New to CamTux?** The [**user guide**](docs/guide/README.md) answers the most common questions, and shows
> step by step, with pictures, how to do things. It is in CamTux as well: *Help › User guide*.

## Highlights

- **Record** the screen on Linux (Wayland or X11), Windows or a Mac, together with the microphone,
  system audio and webcam. Choose a screen, a window or an area, see how loud your microphone is, keep your settings as presets,
  pause whenever you like, and show the shortcuts you press. Each source gets its own track, ready to edit.
- **Edit** on a multi-track timeline: trim, split, ripple-cut, speed, freeze frames,
  markers, undo, autosave and crash recovery. Drop a clip between two others, or change many at once.
- **Make it clear**: callouts and speech bubbles, arrows and highlights, an animated
  library, behaviors, cursor effects and click sounds, zoom-n-pan, 87 transitions, and effects to drag onto a clip.
- **Sound right**: volume points, noise removal, levelling, auto-duck music under speech,
  and automatic silence removal.
- **Caption it**: caption clips, SRT import and export, and local auto captions with Whisper.
- **Export** for YouTube, Discord or a phone with one click, or to MP4, WebM, GIF, MP3, M4A,
  OGG, FLAC or WAV, on the graphics card where it can. What you see in the preview is
  exactly what you get.

## Download

Get the latest version from the [**Releases page**](https://github.com/Triwarr/camtux/releases/latest):

| | Install | Portable (nothing to install) |
|---|---|---|
| **Linux** (x86-64) | `camtux-VERSION-linux-x86_64.tar.gz`: unpack and run `./install.sh` | `CamTux-VERSION-x86_64.AppImage`: `chmod +x` and run |
| **Windows** 10/11 (x64) | `CamTux-VERSION-windows-x64-setup.exe` | `CamTux-VERSION-windows-x64-portable.zip`: unzip, run `camtux.exe` |
| **Mac** (beta; Apple silicon and Intel, macOS 14.2+) | `CamTux-VERSION-macos.dmg`: open it, drag CamTux to Applications | |

On Linux CamTux uses your system's ffmpeg (`sudo pacman -S ffmpeg`; Wayland recording also
needs `gstreamer gst-plugins-base gst-plugin-pipewire`). Files are chosen in your desktop's own
file window; where there is none, CamTux shows one itself. The Windows and Mac packages include
FFmpeg. To build from source instead, see [Install](#install-cachyos--arch).

**Windows says "Windows protected your PC"?** CamTux isn't signed with a paid certificate, so
SmartScreen doesn't know it yet. Choose *More info*, then *Run anyway*. To be sure you have the
real file, compare it with `SHA256SUMS.txt` on the Releases page (`certutil -hashfile FILE SHA256`).

**macOS says it can't check CamTux?** CamTux isn't registered with Apple (that costs money every
year), so after you download it macOS asks you to be sure: click *Done*, open **System Settings ›
Privacy & Security**, scroll down and choose *Open Anyway*. The first time you record, switch CamTux
on under **Screen & System Audio Recording** in the same place, then close CamTux and open it again.
After an update macOS asks for that permission again. The Mac version is new and in **beta**:
please [report](https://github.com/Triwarr/camtux/issues) what doesn't work.

**Updates:** CamTux looks for a newer release when it starts and offers to install it (Update,
Later or Skip this version). **Help > Look for updates** does it on demand, and the
startup check can be switched off there. **Help > What's new** shows the changelog. The check asks
GitHub for the latest version number; nothing about you or your projects is sent. In a terminal:
`camtux --update`. Releases are **signed** since 0.17.2, and CamTux only installs an update whose signature is right.

**Something wrong?** *Help › Report a problem or idea* opens a new issue with your version and kind of computer filled in,
and *Help › Save log for a report* makes a text file with how long things took: no file names, nothing from your
projects. CamTux never sends anything by itself.

## Screenshots

<table>
  <tr>
    <td width="50%"><img src="docs/shots/transitions.png" alt="Transitions panel"><br><b>Transitions</b>: 87 of them in 8 groups, with live preview tiles</td>
    <td width="50%"><img src="docs/shots/library.png" alt="Library panel"><br><b>Library</b>: animated titles, lower thirds, calls to action and your own saved assets</td>
  </tr>
  <tr>
    <td><img src="docs/shots/annotate.png" alt="Annotations panel"><br><b>Annotations</b>: callouts, titles, typewriter text, captions and callout shapes</td>
    <td><img src="docs/shots/behaviors.png" alt="Behaviors panel"><br><b>Behaviors</b>: In / During / Out motion presets, also letter by letter</td>
  </tr>
  <tr>
    <td><img src="docs/shots/audio.png" alt="Audio panel"><br><b>Audio</b>: speed, auto-duck, silence removal, separate audio</td>
    <td><img src="docs/shots/record.png" alt="New recording dialog" width="70%"><br><b>Recording</b>: presets, screen, window or area, microphone level, system audio, webcam, keyboard shortcuts, pause</td>
  </tr>
  <tr>
    <td><img src="docs/guide/images/area.png" alt="Choosing the area to record on the screen itself"><br><b>Area</b>: draw it on the screen, move it, pull its edges, or choose a size</td>
    <td><img src="docs/shots/export.png" alt="Export dialog" width="70%"><br><b>Export</b>: ready-made for YouTube, Discord and phones, or your own presets; graphics card; several at once</td>
  </tr>
</table>

## Features

Feature ideas come from Camtasia, CapCut, Premiere and DaVinci Resolve. Every line of code
is original (clean room), and only open formats are used (.cube LUTs, SRT, ffmpeg filters).

**Recording**
- **Recording presets**: all settings under a name, to choose or start with one click
- An area is drawn, moved and resized on the screen itself, or on a small picture of it
- **One window**: chosen from a list, brought to the front, and recorded where it is
- **A red frame and a timer on the screen** while it records, and neither in the video (not on Wayland)
- **The level of your microphone** before you begin, with a word when nothing is heard or it is too loud
- Large screens (4K) are encoded by the graphics card where possible. On Windows CamTux tries out several ways on your
  computer and takes the quickest; with Intel and AMD graphics the pictures then never have to leave the card
- Screen capture on **Wayland** (xdg-desktop-portal ScreenCast + PipeWire), **X11**, **Windows** and **Mac** (one screen, all of them, or a part that you draw on a picture of the screen; a Mac records one screen or a part of it)
- Microphone, **system audio** and webcam, each on its own track and kept in step for hours; countdown and auto-minimise
- **Pause and go on**: picture, sound, camera and pointer stop together, and each is one file without a gap afterwards
- **Shows your keyboard shortcuts** as keycaps, if you want it: only shortcuts and keys like F5, never what you type, and nothing during a pause
- **`Ctrl+Shift+F9`** starts and stops a recording in any program, **`Ctrl+Shift+F10`** pauses it (X11 and Windows; `Shift+Command+2` and `Option+Command+2` on a Mac; on Wayland bind `camtux --toggle-record` and `camtux --pause-record` to keys)
- Hard to lose: a recorder that stops is started again, a microphone that is unplugged doesn't end the recording,
  the computer stays awake, and what was recorded before a crash or power cut is offered at the next start
- On X11, Windows and Mac a cursor log is recorded too, for cursor effects and click sounds (on X11 also an editable cursor)
- Windows: microphone and system audio through WASAPI (system audio is loopback of any output), webcam through DirectShow. Mac: AVFoundation, and system audio through CoreAudio (macOS 14.6 or newer)
- A recording lands on the timeline as one piece: cut or move the screen and its sound goes along (*Unlink* takes them apart)
- Recordings are kept as separate files in your Videos folder; quitting or switching projects always waits until the take is in the project

**Timeline editing**
- Multi-track timeline: move clips between tracks, trim, split (`S`), duplicate, ripple delete, snapping toggle
- **Several clips at once**: a box, Ctrl+click or groups; move, split, copy, delete or colour them together
- Drop a clip where two others meet and they make room; push everything after a clip along (Shift+drag); close a gap with a right-click
- Small pictures along every clip show what is in each piece
- Drag files from your file manager straight into the media bin or the timeline; drag transitions onto a clip's start or end
- Files that were moved are found again next to the project, or with *Locate…*
- Copy and paste clips, also between projects (the media comes along)
- Range selection → ripple cut (`Ctrl+X`), delete, play the selection (`Shift+Space`), silence it
- Markers (`M`, `[` `]`), with "Copy YouTube chapters"
- Clip speed 10–1600 % (picture, and sound with its pitch kept), freeze frame (`F`)
- Edit while it plays: picture and sound follow at once
- J/K/L shuttle, frame stepping, undo/redo, autosave with crash recovery, recent projects
- **Your own keyboard shortcuts**: click a key in the settings and press the new one
- **Settings** for where files go: put the working files, which can be large, on another disk
- **Templates**: your intro, outro, logo and music, with a place for the next recording
- Nothing is lost by accident: a warning before saving over a project that was changed elsewhere, and when it is open twice
- Splits, cuts and trims keep every animation on its original curve

**Video**
- Canvas: drag to move, drag a corner to scale; rotation and opacity
- Start-to-end animation (Ken Burns presets: slow zoom in/out, pan) and **animation arrows** with easing, draggable right on the clip
- **Behaviors**: In / During / Out motion presets, for whole clips or letter by letter for text
- **Effects**: 18 colour styles, 6 frames and 6 sound effects as tiles, to drag onto a clip or to click
- **Fill** or **Blur the bars** on the picture itself, as long as a clip leaves black bars
- Arrows and lines are aimed by dragging their two ends
- Colour: brightness, contrast, saturation, temperature, vignette, filter presets (Vivid, Warm, Cool, Vintage, Noir, Faded)
- Colour wheels (lift / gamma / gain per channel) and **.cube LUT** support with strength
- Crop, rounded corners, border, drop shadow ("picture-in-picture look")
- Green-screen / colour removal, blurred background fill for vertical video
- HDR videos from phones are shown and exported in ordinary colours
- Annotations: text, titles, typewriter text, lower thirds, captions, arrows, lines, rectangles, ellipses, highlight, spotlight, blur
- **Callouts**: speech bubble, thought cloud, burst, banner, ribbon, sticky note and more, with a draggable tail
- **Styles**: keep the font, colours, padding and corners of a text under a name, for callouts, captions and keycaps
- Text in any script, also right to left, with emoji in the middle of it
- **Emoji**: the full [Fluent Emoji](https://github.com/microsoft/fluentui-emoji) set, searchable
- **Library** of animated titles, lower thirds, chapters, calls to action, intros and outros, plus your own saved assets
- **Cursor effects** (X11, Windows and Mac recordings): highlight, spotlight, magnifier, click rings and ripples, an editable cursor, and **click sounds**
- **Transitions**: 87 in 8 groups (dips, whips, spins, flips, cubes, wipes, shape irises, patterns, glitch/VHS) with live previews
- Zoom-n-pan keyframes with a draggable frame on the canvas
- Voice narration recorded over the timeline
- Video scopes: luma waveform + RGB histogram

**Audio**
- Import MP3, WAV, FLAC, OGG, M4A, Opus, AAC and more; waveforms on every clip
- Volume points (envelope) drawn on the waveform, quick "duck here"
- Fades, volume up to 400 %, noise removal, volume levelling, compressor, bass/treble, mono
- **Remove silences** automatically (threshold + minimum length), keeping all tracks in sync
- **Auto-duck** music under speech on other tracks
- Separate video and audio; level meter during playback

**Captions**
- Caption clips on a Captions track, SRT and VTT import, SRT export (burned into video exports too)
- **Auto captions** with local Whisper speech recognition (whisper.cpp or openai-whisper), in the language you choose; one button gets it ready, and nothing leaves your computer

**Export**
- **Ready-made**: YouTube 1080p and 4K, Discord under 10 or 25 MB, Vertical 9:16 with a choice of what is in the picture
- **Your own presets**: change a ready-made one or begin from nothing, and keep it under a name
- Under any size limit you type in, worked out for the best picture that fits
- Video: MP4 (H.264/AAC), WebM (VP9/Opus), animated GIF, at 100/75/50/25 % size
- **On the graphics card** where it can: NVENC, VAAPI, Quick Sync, AMF, VideoToolbox, tried out first, with the processor as the fallback. Pictures are drawn by several processor cores at a time
- **A queue**: several projects, sizes, or a file for each part between the markers, while you go on editing
- Audio: MP3, M4A, OGG, FLAC, WAV
- **A whole project in one file**: *File › Save a copy with all media* puts the project and every video, sound and picture
  in one `.camtux` file, as a backup or to take to another computer (a zip file inside; an ordinary project file stays small)
- Whole timeline or the selected range; optional loudness normalisation (−14 / −16 / −23 LUFS)
- Quick editing of large videos: small preview copies are made in the background, and the exact
  picture is shown when the playhead rests
- Current frame as PNG; preview and export share one compositor, so what you see is what you get

## Install (CachyOS / Arch)

```bash
sudo pacman -S --needed rust ffmpeg gstreamer gst-plugins-base gst-plugin-pipewire \
                         xdg-desktop-portal libpulse curl
# plus the portal backend for your desktop, e.g. xdg-desktop-portal-kde or -gnome or -hyprland
./install.sh
```

`install.sh` builds a release binary and installs it to `~/.local/bin/camtux`, with a
desktop entry, the app icon, and the emoji set (downloaded and checksummed). Or just run
it in place:

```bash
cargo run --release
```

Debian/Ubuntu equivalents: `ffmpeg gstreamer1.0-tools gstreamer1.0-plugins-base
gstreamer1.0-pipewire pulseaudio-utils libxkbcommon-dev`.

### Windows

Download the installer or the portable zip from the Releases page. To build it yourself:
install Rust, put `ffmpeg.exe`, `ffprobe.exe` and `ffplay.exe` on the PATH (or next to
`camtux.exe`) and run `cargo build --release`.

### Mac

Download the disk image from the Releases page. To build it yourself: install Rust and ffmpeg
(`brew install ffmpeg`) and run `cargo run --release`. `packaging/macos` has the scripts that build
the app: `ffmpeg.sh` (its own ffmpeg) and `bundle.sh` (CamTux.app and the disk image).

### Start, pause and stop recording from any program

`Ctrl+Shift+F9` does it on X11 and Windows while CamTux is open, `Shift+Command+2` on a Mac (pause: `Ctrl+Shift+F10`, `Option+Command+2`). Wayland doesn't let programs
have such keys: add a custom shortcut in your desktop settings that runs:

```
camtux --toggle-record
camtux --pause-record
```

## Keyboard shortcuts

(On a Mac: Command instead of Ctrl. You can choose other keys in *File › Settings…*)

| Key | Action |
| --- | --- |
| Space / Shift+Space | Play-pause / play the selected range |
| J / K / L | Back 5 s / stop / play |
| ← / → , Home / End | Frame step, start / end |
| S | Split selected clip (or all clips) at the playhead |
| Del / Shift+Del | Delete / ripple delete |
| Ctrl+X | Cut the clip; a selected range is cut out and the gap closed |
| Ctrl+C / Ctrl+V / Ctrl+D | Copy / paste at playhead / duplicate |
| M, [ , ] | Add marker, previous / next marker |
| Ctrl+G / Ctrl+Shift+G | Group / ungroup |
| Ctrl+A , Shift+→ / Ctrl+Shift+→ | Select everything, all after it on its track / on all tracks |
| F | Freeze frame (3 s) |
| Ctrl+Z / Ctrl+Y | Undo / redo |
| Ctrl+wheel | Zoom the timeline |
| Ctrl+Shift+F9 / Ctrl+Shift+F10 | Start or stop / pause a recording, in any program |
| Ctrl+R / Ctrl+I / Ctrl+E | Record / import / export |
| Ctrl+S / Ctrl+O / Ctrl+N | Save / open / new project |

Timeline tips: drag on an empty lane or Shift-drag the ruler to select a range;
double-click a selected clip's yellow line to add a volume point, drag points to shape it,
double-click a point to remove it.

## How it works

| Module | Role |
| --- | --- |
| `model/` | The project: tracks, clips (`clip.rs`), texts and shapes, transitions, looks; editing (`edits.rs`), the project file (`file.rs`), undo (`history.rs`) |
| `render/` | Compositor (tiny-skia): videos (`decoder.rs`, `videos.rs`), texts, cursor effects, looks and shapes (`paint.rs`), zoom and placing |
| `text.rs` | Text: fonts and fallbacks, shaping, right-to-left, wrapping, emoji |
| `player.rs` | Playback in step: one clock for picture and sound, the sound card |
| `sound_in.rs` | The sound recorder: a second copy of CamTux that writes a microphone or an output to a file |
| `system.rs` | What differs per system: screens, the global shortcut, staying awake, tied helper programs |
| `motion.rs` | Behaviors, animation arrows and easing curves |
| `library.rs` | Built-in and saved library assets |
| `studio.rs` | Library, Behaviors, Animations, Cursor and Narration panels |
| `transitions.rs` | Transition engine: motion, reveal masks, layer effects, colour dips, preview tiles |
| `preview.rs` | Background threads rendering preview frames: quick ones for scrubbing and playback, exact ones when the playhead rests |
| `update.rs` | Updates from GitHub releases: check, download, signature and checksum, install, restart |
| `proxy.rs` | Preview copies of videos: built in the background, cached, cleaned up |
| `export/` | Exports (`video.rs`), drawing with several cores (`drawing.rs`), the graphics card's encoders (`encoder.rs`), ready-made ones (`presets.rs`), the sound mix as an ffmpeg graph (`mix.rs`), click sounds (`clicks.rs`), the sound of playback (`heard.rs`) |
| `color.rs` | .cube 3D LUT parser + trilinear lookup, scope statistics |
| `extras.rs` | Markers/chapters, captions + SRT + Whisper, auto-duck, freeze frame, clipboard, autosave, recents |
| `record.rs` | Recorders (portal + PipeWire + GStreamer on Wayland, x11grab on X11, PulseAudio, V4L2) |
| `marks.rs`, `windows.rs` | The red frame and the timer on the screen; the windows of other programs |
| `record_screen.rs` | How a screen is encoded while it is recorded: the processor, or the graphics card for large ones, and trying out which way is quicker |
| `record_pause.rs` | Pausing: the clock that stands still, and joining the pieces |
| `keys.rs` | Keyboard shortcuts: noting them (and only them), and showing them |
| `styles.rs`, `templates.rs` | Saved looks of texts; projects as templates |
| `record_win.rs` | Windows recorders (desktop duplication or gdigrab, WASAPI capture helper, DirectShow), toggle shortcut |
| `record_mac.rs`, `mac.rs` | Mac recorders (AVFoundation), and what CamTux asks of macOS: permissions, the shortcut, files from the Finder |
| `sound_card.rs` | Recording sound on Windows and the Mac: WASAPI and CoreAudio |
| `choose.rs` | Choosing files: the desktop's file window, `zenity`, or CamTux's own where a Linux desktop has none |
| `proc.rs` | Starting helper programs (no console windows on Windows), checksums |
| `media.rs` | ffprobe import, thumbnails, waveform peaks, cursor logs |
| `emoji.rs`, `wayland_dnd.rs` | Emoji pack, native Wayland drag and drop |
| `keymap.rs` | What the keys do: one list for the editor, the menus, the F1 window and the settings |
| `help.rs` | Help menu, shortcuts window, About |
| `links.rs`, `log.rs` | Opening web pages, problem reports; the log with timings and the kind of computer |
| `guide.rs` | The user guide inside CamTux (from `docs/guide`), and the "?" marks |
| `pack.rs` | A project with all its media in one file: packing, unpacking |
| `app/` | The editor: state (`mod.rs`), one frame (`frame.rs`), playback, editing, recording, importing, project files, exporting, menus and top bar (`toolbar.rs`), shortcuts, dialogs |
| `timeline.rs`, `canvas.rs`, `panels.rs` | The timeline, the canvas, the panels at the sides |
| `theme.rs`, `changelog.rs`, `mac_menu.rs` | Colours and controls; the changelog window; the menu bar of a Mac |

Recordings are saved in `~/Videos/CamTux/recording-<timestamp>/` (your Videos folder) as separate files
(`screen.mp4`, `microphone.wav`, `system-audio.wav`, `webcam.mp4`).

## Known limitations

- On Wayland the cursor is baked into the video (portals don't give apps cursor
  positions), so cursor effects and click sounds only work on recordings made under X11,
  Windows or on a Mac. The editable cursor layer needs X11.
- On Windows and the Mac the cursor is drawn into the video; effects and click sounds use the cursor log.
- Auto captions download what they need once (*Get auto captions*, 150 MB); after that everything runs locally.
- Preview copies of videos (for quick jumping and playback) take some disk space: at most 10 GB
  in the cache folder. Until a new video's copy is ready, jumping in it is slower. Export always
  uses the originals at full resolution.

## Tests

```bash
cargo test --release                               # the whole suite (needs ffmpeg)
cargo clippy --release --all-targets -- -D warnings
CAMTUX_REC_TEST=1 cargo test --release record_x11  # also records the screen: needs an X11 session
CAMTUX_TESTMEDIA=/dir/with/clip.mp4+song.mp3+logo.png+gap.mp3 cargo test --release export_everything
```

GitHub Actions runs clippy and the full suite on every push.

Releases are signed as soon as `assets/update.pub` holds a key: the owner makes it once with
`tools/signing-key.sh`, and the release workflow signs `SHA256SUMS.txt` with the secret `MINISIGN_KEY`.
Check one yourself with `minisign -V -p assets/update.pub -m SHA256SUMS.txt`.

## License

Copyright (C) 2026 Triwar Design.

CamTux is free software: you can redistribute it and/or modify it under the terms of the
[GNU General Public License](LICENSE) as published by the Free Software Foundation, either
version 3 of the License, or (at your option) any later version. It comes with no warranty.

Releases up to and including 0.9.0 were published under the MIT licence.

## Credits

- Emoji: [Fluent Emoji](https://github.com/microsoft/fluentui-emoji) by Microsoft, MIT licence. Downloaded on install; not included in this repository.
- App icon: made for CamTux.
- The Windows packages include [FFmpeg](https://ffmpeg.org) (GPL) from the [BtbN builds](https://github.com/BtbN/FFmpeg-Builds), run as separate programs.
- The Mac app includes FFmpeg (GPL), built from source by `packaging/macos/ffmpeg.sh`, with x264, libvpx, Opus, Vorbis, LAME, zimg and dav1d.

---

<p align="center">
  <a href="https://www.opensourcealternatives.to"><img src="https://www.opensourcealternatives.to/badge-osa.svg" alt="As seen on Open Source Alternatives"></a>
</p>
