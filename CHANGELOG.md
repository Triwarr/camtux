# Changelog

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
