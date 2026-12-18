# CamTux

A screen recorder and video/audio editor for Linux, written in Rust. Its workflow
follows Camtasia's (record → edit on a multi-track timeline → export), but it is an
independent clean-room implementation: no code, assets or branding from TechSmith.

Layout: media bin and tools on the left, preview canvas in the centre, properties on the right, timeline along the bottom.

## Features

**Recording**
- Screen capture on **Wayland** (xdg-desktop-portal ScreenCast + PipeWire) and **X11** (ffmpeg x11grab)
- Microphone, system audio ("what you hear") and webcam, each on its own track
- Countdown, auto-minimise, and a global start/stop command: `camtux --toggle-record`
- On X11 the cursor position is logged too, so you can add a cursor highlight later

**Editing**
- Multi-track timeline: move between tracks, trim edges, split (`S`), duplicate, delete, snapping
- Range selection (drag on an empty lane, or Shift-drag the ruler) → **ripple cut** (`Ctrl+X`) or delete
- Waveforms on every clip with sound; track mute / hide / lock
- Canvas: drag to move, drag a corner to scale, rotation and opacity in Properties
- Annotations: text callouts, titles, lower thirds, arrows, lines, rectangles, ellipses
- Focus & privacy: highlight, spotlight, blur region
- Transitions: fade, slide (4 directions), zoom — on the way in and out of any clip
- **Zoom-n-pan** keyframes with a draggable frame on the canvas
- Separate video and audio; per-clip volume, fades, noise removal, volume levelling
- Undo / redo for everything; projects save as `.camtux` (JSON)

**Audio / MP3**
- Import MP3, WAV, FLAC, OGG, M4A, Opus…; cut, trim, split, fade and adjust volume
- Export the mix as **MP3** (96–320 kbps) or WAV — whole timeline or just the selected range

**Export**
- MP4 (H.264 + AAC), rendered by the same compositor as the preview, so what you see is what you get

## Install (CachyOS / Arch)

```bash
sudo pacman -S --needed rust ffmpeg gstreamer gst-plugins-base gst-plugin-pipewire \
                         xdg-desktop-portal libpulse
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
| Space | Play / pause |
| S | Split selected clip (or all clips) at the playhead |
| Del / Backspace | Delete selected clip or range |
| Ctrl+X | Ripple-cut the selected range |
| Ctrl+D | Duplicate clip |
| Ctrl+Z / Ctrl+Y | Undo / redo |
| ← / → | Previous / next frame |
| Home / End | Start / end |
| Ctrl+wheel | Zoom the timeline |
| Ctrl+R | Start / stop recording |
| Ctrl+I / Ctrl+E | Import / export |
| Ctrl+S / Ctrl+O / Ctrl+N | Save / open / new project |

## How it works

| Module | Role |
| --- | --- |
| `model.rs` | Project, tracks, clips, annotations, zoom keys; split / ripple-cut; undo history |
| `render.rs` | Compositor (tiny-skia): video frames, text (ab_glyph + fontconfig), shapes, blur, transitions, zoom |
| `preview.rs` | Background thread rendering preview frames for scrubbing and playback |
| `export.rs` | Audio mix graph (ffmpeg filter_complex), MP4/MP3/WAV export, audio preview playback |
| `record.rs` | Recorders (portal + PipeWire + GStreamer on Wayland, x11grab on X11, PulseAudio, V4L2) |
| `media.rs` | ffprobe import, thumbnails, waveform peaks, cursor logs |
| `app.rs`, `timeline.rs`, `canvas.rs`, `panels.rs` | egui user interface |

Recordings are saved in `~/Videos/CamTux/recording-<timestamp>/` as separate files
(`screen.mp4`, `microphone.wav`, `system-audio.wav`, `webcam.mp4`).

## Known limitations

- On Wayland the cursor is baked into the video (portals don't give apps cursor
  positions), so cursor highlight only works on recordings made under X11.
- Noise removal and volume levelling are heard in the export, not in live preview.
- Preview is rendered at reduced size for speed; export is always full resolution.

## Tests

```bash
cargo test                                         # model tests
CAMTUX_TESTMEDIA=/dir/containing/clip.mp4+song.mp3+logo.png cargo test --release export_everything
CAMTUX_REC_TEST=1 cargo test --release record_x11  # needs an X11 session
```

## License

MIT — see [LICENSE](LICENSE). Free to use, modify and redistribute.
