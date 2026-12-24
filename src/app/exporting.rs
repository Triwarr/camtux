//! Exporting: what the dialog knows, and starting one.

use super::*;

#[derive(Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ExportDialog {
    pub kind: usize, // index into EXPORT_KINDS
    pub crf: u32,
    pub kbps: u32,
    pub gif_fps: u32,
    pub scale: f32,
    #[serde(default = "half")]
    pub gif_scale: f32,
    pub only_range: bool,
    pub normalize: bool,
    pub lufs: f32,
}

pub(super) fn half() -> f32 {
    0.5
}

pub const EXPORT_KINDS: [&str; 8] = ["MP4", "WebM", "GIF", "MP3", "M4A", "OGG", "FLAC", "WAV"];

pub const EXPORT_MP3: usize = 3;

impl ExportDialog {
    pub fn kind(&self) -> ExportKind {
        match self.kind {
            0 => ExportKind::Mp4 { crf: self.crf },
            1 => ExportKind::WebM { crf: self.crf + 12 },
            2 => ExportKind::Gif { fps: self.gif_fps },
            3 => ExportKind::Mp3 { kbps: self.kbps },
            4 => ExportKind::M4a { kbps: self.kbps },
            5 => ExportKind::Ogg { kbps: self.kbps },
            6 => ExportKind::Flac,
            _ => ExportKind::Wav,
        }
    }
}

impl App {
    /// An export is being made right now.
    pub fn exporting(&self) -> bool {
        self.export_job.as_ref().is_some_and(|j| j.result.lock().is_ok_and(|r| r.is_none()))
    }

    // ------------------------------------------------------------ export

    pub fn start_export(&mut self) {
        if self.exporting() {
            return;
        }
        let Some(d) = &self.export_dialog else { return };
        let loud = if d.normalize && d.kind != 2 { Some(d.lufs) } else { None };
        let kind = d.kind();
        let (ext, label) = (kind.ext(), kind.label());
        let scale = if d.kind == 2 { d.gif_scale } else { d.scale };
        let range = if d.only_range { self.range } else { None };
        let base = self
            .path
            .as_ref()
            .and_then(|p| p.file_stem())
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| "export".into());
        let Some(out) = self.dialog("Export")
            .add_filter(label, &[ext])
            .set_file_name(format!("{base}.{ext}"))
            .save_file()
        else {
            return;
        };
        let Some(out) = self.with_ending(out, ext) else { return };
        self.last_export = self.export_dialog.take();
        self.remember_settings();
        self.export_began = Some(Instant::now());
        self.stop_playback();
        self.export_job = Some(export::start_export(self.project.clone(), out, kind, range, scale, loud));
    }

    pub fn open_export_dialog(&mut self) {
        if self.exporting() {
            self.status = "An export is still being made: wait for it, or cancel it first".into();
            return;
        }
        self.export_job = None;
        if self.project.duration() <= 0.0 {
            self.status = "There is nothing on the timeline to export yet".into();
            return;
        }
        // (a range left over from editing isn't meant: it is offered, not
        // assumed)
        let audio_only = self.project.tracks.iter().flat_map(|t| &t.clips).all(|c| {
            c.media_id().and_then(|m| self.project.media(m)).map(|m| m.kind == MediaKind::Audio).unwrap_or(false)
        }) && self.project.duration() > 0.0;
        // (as it was the last time, if that still makes sense)
        if let Some(mut d) = self.last_export.clone().filter(|d| d.kind < EXPORT_KINDS.len() && (!audio_only || d.kind >= EXPORT_MP3)) {
            d.only_range = false;
            self.export_dialog = Some(d);
            return;
        }
        self.export_dialog = Some(ExportDialog {
            kind: if audio_only { EXPORT_MP3 } else { 0 },
            crf: 20,
            kbps: 192,
            gif_fps: 12,
            scale: 1.0,
            gif_scale: 0.5,
            only_range: false,
            normalize: false,
            lufs: -14.0,
        });
    }
}
