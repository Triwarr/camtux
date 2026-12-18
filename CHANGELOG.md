# Changelog

## 0.5.0 — 2026-12-18

**Drag and drop from the desktop**
- Drag files from your file manager onto CamTux: drop on the Media panel to add them to
  Media, or on the timeline to add them at the end of the timeline. Both areas light up
  while you drag. A dropped `.camtux` project opens.
- Works on Wayland too: winit (under eframe) has no Wayland drag-and-drop, so CamTux
  listens on the Wayland data device itself (`src/wayland_dnd.rs`). Tested with a real
  drag in a headless sway session; `CAMTUX_DND_DEBUG=1` prints the events
- Files that are already in Media are reused instead of imported twice

**System audio**
- The record dialog has a "System audio" choice: Off, Default output, or any output
  device. It records to its own track, separate from the microphone
- Works without `pactl` (falls back to PulseAudio/PipeWire's default monitor) and says
  so if system audio can't be started instead of skipping it silently

## 0.4.2 — 2026-12-18

**Fixes from re-review #4 (#1)**
- T7: colour dips (fade through black/white, flash, light burn, TV switch, snapshot)
  now tint the clip's own pixels instead of painting a box over its whole area, so
  transparent text padding, shapes, crops, rounded corners, keyed-out areas and PNG
  alpha stay see-through; new test `dips_keep_transparency`
- N1: reading a waveform cache marks it as used, so the 90-day prune only removes
  caches that really went unused
- N2: the mask-intersection code is its own function (`reveal_mask`) with a direct test

## 0.4.1 — 2026-12-18

**Fixes from re-review #3 (#1)**
- T1: fade through black/white, flash, light burn, TV switch and snapshot now only tint
  the clip they're on, not the whole frame; audio clips get no picture transitions
  (the panel explains to use fade in/out instead)
- T2: leaving iris shapes (heart, star, triangle) keep their orientation; only wipes
  and other directional reveals continue in the partner's direction
- T3: an in and an out transition that overlap now both apply (the masks intersect);
  when trims or speed changes make them longer than the clip they share it
- T4: Strobe flashes at most 3 times a second; flashing transitions carry a
  photosensitivity note in their tooltip
- T5/T6: the preview cards are drawn in memory (no PNG cache, no ffmpeg, no first-open
  hitch); RGB split reuses its buffer; the "every transition" test now also fails a
  transition that changes nothing; new tests for dips, exit shapes and overlapping reveals
- O1: the UI no longer deep-copies the project every frame; it compares in place and
  clones only after a change
- O2: the waveform cache uses a fixed FNV-1a hash; old cache files and ones unused for
  90 days are removed at start-up

## 0.4.0 — 2026-12-18

**89 transitions with live previews**
- Eight groups: fade & dip (fade through black/white, flash, blur dissolve, ghost,
  light burn), slide & whip (whip pans with motion blur, drop, rise, swap, card swipe,
  elastic), zoom & spin (zoom in/out, pop, zoom blur, spin, twirl, zoom spin, spiral,
  roll, bounce, stretch, squeeze, TV switch), 3D & flip (flips, card flip, four cubes,
  door, swing, fold), wipes (hard and gradient wipes, diagonal, barn doors, clock, fan),
  shapes (circle grow/close, box, diamond, star, heart, plus, triangle, circle sides,
  diamond spin), patterns (blinds, checkerboard, stripes, pixel dissolve, hex blocks,
  diamonds, dots, zipper, mosaic, rain) and stylized (glitch, RGB split, pixelate,
  pixel storm, snapshot, shake, strobe, static noise, VHS)
- Transitions panel: search, category filter, preview tiles rendered by CamTux's own
  compositor (hover to play, click to pick, double-click to apply to both ends)
- Works on video, images, text and shapes; the preview and the export use the same code
- Older projects open unchanged

**Fixes from re-review #2 (#1)**
- L1: stray autosave lock files are cleaned up; each session removes its own files on exit
- L2: long volume envelopes become a balanced expression tree (~30x faster to evaluate)
- L3: the orphan autosave stays locked while the recover prompt is open
- L4: the autosave test uses its own directory (`CAMTUX_STATE_DIR`)
- L5: opening a project lists anything it had to repair (overlaps moved, missing media dropped)
- L6: clippy is clean (all targets)
- Older items: one reused mask buffer instead of a full-frame allocation per masked clip,
  imports run on two worker threads instead of one thread each, and "Export frame as PNG"
  renders in the background
- Whisper model download is pinned to a fixed revision and checked with SHA-256

## 0.3.0 — 2026-12-18

**New look ("Midnight" theme)**
- Branded header with grouped actions, icon tool rail, uppercase section headings
- Desktop UI font (Inter / Cantarell / Noto / Fira when installed), layered dark palette, teal accent
- Canvas with soft shadow, pill transport bar, timeline with coloured track tags,
  rounded gradient clips, label pills, icon toggles and a playhead handle

**Fixes from the re-review (#1)**
- N1: autosaves are named per session and owned through a file lock, so PID reuse can't hide or delete them
- N2: closing during a recording waits until the recording is on the timeline
- N3: only known media file types are read (no playlists / ffconcat)
- N4: envelopes keep up to 8000 points exactly; beyond that the least important points go first
- N5: preview filter-graph files are cleaned up
- N6: clips with missing media are dropped, `src_in` is kept inside the media; unsafe paths stay visible but are never read
- N7: recorded streams are aligned by when their first sample arrived (from ffmpeg progress reports), not by process start; screen/webcam encode with zero-latency so the measurement isn't skewed
- N8: saving keeps symlinks and permissions and syncs the directory
- `peaks()` no longer leaves a zombie on read errors; portal token saved 0600
- End-to-end tests generate their own media with ffmpeg test sources

## 0.2.0 — 2026-12-18

A full recording, video and audio editing suite.

**Audio editor**
- Volume points (envelope) on the waveform, "duck here", auto-duck music under speech
- Remove silences automatically; silence or play a selected range
- Clip speed 10–1600 % with pitch kept; compressor, bass/treble, mono, noise removal, levelling
- Level meter; export to MP3, M4A, OGG, FLAC and WAV with optional loudness normalisation

**Video**
- Colour controls, filter presets, lift/gamma/gain colour wheels, .cube LUTs, video scopes
- Crop, rounded corners, border, drop shadow, green-screen removal, blurred background fill
- Start/end animation (Ken Burns), typewriter text, Pop transition, freeze frame
- Export to MP4, WebM and GIF at 100/75/50/25 % size, or a single frame as PNG

**Workflow**
- Markers with YouTube chapters, captions with SRT import/export, auto captions via Whisper
- Copy/paste, ripple delete, J/K/L, snapping toggle, autosave with crash recovery, recent projects
- X11 custom recording area

**Fixes from the code review (#1)**
- No panics on narrow projects or very short clips
- Closing during a recording finishes and saves it; recordings are crash-safe
- Projects and LUTs are validated on load; ffmpeg only reads local files
- Safe, atomic export and save; hardened `--toggle-record` socket; verified model download

## 0.1.0 — 2026-12-18

First version: screen, microphone, system audio and webcam recording; multi-track
timeline; annotations, transitions, zoom-n-pan; MP4 and MP3 export.
