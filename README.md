# CamTux

A screen recorder and video/audio editor for Linux, written in Rust. Its workflow
follows Camtasia's (record → edit on a multi-track timeline → export), but it is an
independent clean-room implementation: no code, assets or branding from TechSmith.

![CamTux](docs/screenshot.png)

Layout: tool rail and media bin on the left, preview canvas in the centre, properties on the right, timeline along the bottom.

## Features

A full recording + video + audio suite. Feature ideas are inspired by Camtasia, CapCut,
Premiere and DaVinci Resolve; every line of code is original (clean room), and only open
formats are used (.cube LUTs, SRT, ffmpeg filters).

**Recording**
- Screen capture on **Wayland** (xdg-desktop-portal ScreenCast + PipeWire) and **X11** (ffmpeg x11grab, full screen or custom area)
- Microphone, system audio and webcam, each on its own track; countdown, auto-minimise
- Global start/stop: `camtux --toggle-record` (bind it to a key); a failing mic/camera is skipped, not fatal
- X11 cursor log for cursor highlight effects

**Timeline editing**
- Multi-track timeline: move between tracks, trim, split (`S`), duplicate, copy/paste, ripple delete, snapping toggle
- Range selection → ripple cut (`Ctrl+X`), delete, play selection (`Shift+Space`), silence
- Markers (`M`, `[` `]`), with "Copy YouTube chapters"
- Clip speed 10–1600 % (picture and pitch-preserved sound), freeze frame (`F`)
- J/K/L shuttle, frame stepping, undo/redo, autosave + crash recovery, recent projects

**Video**
- Canvas: drag to move, drag a corner to scale; rotation, opacity
- Animation between a start and end position (Ken Burns presets: slow zoom in/out, pan)
- Colour: brightness, contrast, saturation, temperature, vignette, filter presets (Vivid, Warm, Cool, Vintage, Noir, Faded)
- Colour wheels (lift / gamma / gain per channel) and **.cube LUT** support with strength
- Crop, rounded corners, border, drop shadow ("picture-in-picture look")
- Green-screen / colour removal, blurred background fill for vertical video
- Annotations: text, titles, typewriter text, lower thirds, captions, arrows, lines, rectangles, ellipses, highlight, spotlight, blur
- Library of animated titles, lower thirds, calls to action and more, plus your own saved assets
- Behaviors (In / During / Out motion presets) and animation arrows with easing
- Cursor effects: highlight, spotlight, magnifier, click rings/ripples, editable cursor (X11)
- Voice narration recorded over the timeline
- Callout shapes (speech bubble, thought cloud, burst, banner, ribbon…) and the full emoji set
- 89 transitions in 8 groups (dips, whips, spins, flips, cubes, wipes, shape irises, patterns, glitch/VHS) with live preview tiles
- Zoom-n-pan keyframes with a draggable frame on the canvas
- Video scopes: luma waveform + RGB histogram

**Audio**
- Import MP3, WAV, FLAC, OGG, M4A, Opus, AAC…; waveforms on every clip
- Volume points (envelope) drawn on the waveform, quick "duck here"
- Fades, volume up to 400 %, noise removal, volume levelling, compressor, bass/treble, mono
- **Remove silences** automatically (threshold + minimum length), keeping all tracks in sync
- **Auto-duck** music under speech on other tracks
- Separate video and audio; level meter during playback

**Captions**
- Caption clips on a Captions track, SRT import/export (burned into video exports too)
- **Auto captions** with local Whisper speech recognition (whisper.cpp or openai-whisper)

**Export**
- Video: MP4 (H.264/AAC), WebM (VP9/Opus), animated GIF — at 100/75/50/25 % size
- Audio: MP3, M4A, OGG, FLAC, WAV
- Whole timeline or selected range; optional loudness normalisation (−14 / −16 / −23 LUFS)
- Current frame as PNG; preview and export share one compositor (what you see is what you get)

## Install (CachyOS / Arch)

```bash
sudo pacman -S --needed rust ffmpeg gstreamer gst-plugins-base gst-plugin-pipewire \
                         xdg-desktop-portal libpulse curl
# optional, for auto captions:
paru -S whisper.cpp        # or: pipx install openai-whisper
# plus the portal backend for your desktop, e.g. xdg-desktop-portal-kde or -gnome or -hyprland
./install.sh
```

`install.sh` builds a release binary and installs it to `~/.local/bin/camtux` with a
desktop entry and icon. Or just run it in place:

```bash
cargo run --release
```

Debian/Ubuntu equivalents: `ffmpeg gstreamer1.0-tools gstreamer1.0-plugins-base
gstreamer1.0-pipewire pulseaudio-utils libxkbcommon-dev`.

### Start/stop recording from a keyboard shortcut

Add a custom shortcut in your desktop settings that runs:

```
camtux --toggle-record
```

## Keyboard shortcuts

| Key | Action |
| --- | --- |
| Space / Shift+Space | Play-pause / play the selected range |
| J / K / L | Back 5 s / stop / play |
| ← / → , Home / End | Frame step, start / end |
| S | Split selected clip (or all clips) at the playhead |
| Del / Shift+Del | Delete / ripple delete |
| Ctrl+X | Ripple-cut the selected range |
| Ctrl+C / Ctrl+V / Ctrl+D | Copy / paste at playhead / duplicate |
| M, [ , ] | Add marker, previous / next marker |
| F | Freeze frame (3 s) |
| Ctrl+Z / Ctrl+Y | Undo / redo |
| Ctrl+wheel | Zoom the timeline |
| Ctrl+R / Ctrl+I / Ctrl+E | Record / import / export |
| Ctrl+S / Ctrl+O / Ctrl+N | Save / open / new project |

Timeline tips: drag on an empty lane or Shift-drag the ruler to select a range;
double-click a selected clip's yellow line to add a volume point, drag points to shape it,
double-click a point to remove it.

## How it works

| Module | Role |
| --- | --- |
| `model.rs` | Project, tracks, clips, annotations, zoom keys; split / ripple-cut; undo history |
| `render.rs` | Compositor (tiny-skia): video frames, text (ab_glyph + fontconfig), shapes, blur, zoom |
| `motion.rs` | Behaviors and animation arrows |
| `library.rs` | Built-in and saved library assets |
| `studio.rs` | Library, Behaviors, Animations, Cursor and Narration panels |
| `transitions.rs` | Transition engine: motion, reveal masks, layer effects, colour dips, preview tiles |
| `preview.rs` | Background thread rendering preview frames for scrubbing and playback |
| `export.rs` | Audio mix graph (ffmpeg filter_complex: speed, envelopes, effects), all exports, silence detection, audio preview |
| `color.rs` | .cube 3D LUT parser + trilinear lookup, scope statistics |
| `extras.rs` | Markers/chapters, captions + SRT + Whisper, auto-duck, freeze frame, clipboard, autosave, recents |
| `record.rs` | Recorders (portal + PipeWire + GStreamer on Wayland, x11grab on X11, PulseAudio, V4L2) |
| `media.rs` | ffprobe import, thumbnails, waveform peaks, cursor logs |
| `app.rs`, `timeline.rs`, `canvas.rs`, `panels.rs` | egui user interface |

Recordings are saved in `~/Videos/CamTux/recording-<timestamp>/` as separate files
(`screen.mp4`, `microphone.wav`, `system-audio.wav`, `webcam.mp4`).

## Known limitations

- On Wayland the cursor is baked into the video (portals don't give apps cursor
  positions), so cursor highlight only works on recordings made under X11.
- Auto captions need Whisper installed (see Install); everything runs locally.
- Preview is rendered at reduced size for speed; export is always full resolution.

## Tests

```bash
cargo test                                         # model tests
CAMTUX_TESTMEDIA=/dir/containing/clip.mp4+song.mp3+logo.png cargo test --release export_everything
CAMTUX_REC_TEST=1 cargo test --release record_x11  # needs an X11 session
# export tests also need gap.mp3: a 6 s tone with silence from 2-4 s
```

## License

MIT — see [LICENSE](LICENSE). Free to use, modify and redistribute.

## Credits

Emoji: [Fluent Emoji](https://github.com/microsoft/fluentui-emoji) by Microsoft, MIT licence. Downloaded on install; not included in this repository.
