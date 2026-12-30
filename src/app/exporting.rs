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
    /// A video this high (or wide, for a tall one), whatever the project is;
    /// instead of `scale`.
    #[serde(default)]
    pub short: Option<u32>,
    /// MP4: no larger than this many megabytes. 0: as large as it gets.
    #[serde(default)]
    pub fit_mb: u32,
    pub only_range: bool,
    pub normalize: bool,
    pub lufs: f32,
    /// One of the ready-made ones, instead of all of the above.
    #[serde(default)]
    pub preset: Option<export::Preset>,
    #[serde(default)]
    pub framing: export::Framing,
    #[serde(default)]
    pub engines: export::Engines,
    /// A file for each part between the markers, and other projects too.
    #[serde(skip)]
    pub by_markers: bool,
    #[serde(skip)]
    pub others: Vec<PathBuf>,
}

pub(super) fn half() -> f32 {
    0.5
}

pub const EXPORT_KINDS: [&str; 8] = ["MP4", "WebM", "GIF", "MP3", "M4A", "OGG", "FLAC", "WAV"];

pub const EXPORT_MP3: usize = 3;

impl ExportDialog {
    /// How large a video of this project gets (1: as it is).
    pub fn size(&self, p: &Project) -> f32 {
        match self.kind {
            2 => self.gif_scale,
            _ => self.short.map_or(self.scale, |s| s as f32 / p.width.min(p.height).max(1) as f32),
        }
    }
    pub fn kind(&self) -> ExportKind {
        match self.kind {
            0 if self.fit_mb > 0 => ExportKind::Fit { bytes: self.fit_mb as u64 * 1_000_000 },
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

/// The tall picture in the export window, made on a thread.
#[derive(Default)]
pub struct TallShot {
    /// What it shows; what is being made.
    of: Option<(export::Framing, f64)>,
    making: Option<((export::Framing, f64), Receiver<egui::ColorImage>)>,
    tex: Option<egui::TextureHandle>,
}

/// What comes of a video that has to stay under so many bytes.
fn fits(ui: &mut egui::Ui, p: &Project, secs: f64, bytes: u64) {
    let weak = |ui: &mut egui::Ui, s: String| {
        ui.label(RichText::new(s).weak());
    };
    match export::squeeze(p, secs, bytes) {
        Some(s) => {
            ui.label(format!("{} × {}, {} frames per second, {} kbit/s", s.w, s.h, s.fps, s.video_kbps + s.audio_kbps));
            weak(ui, format!("Worked out for {}, so that it stays under {} MB. It is encoded twice to look its best, which takes a little longer.", fmt_time(secs), bytes / 1_000_000));
            if s.video_kbps < 350 {
                weak(ui, "That is little for so long a video: small letters may be hard to read. A shorter part looks better.".into());
            }
        }
        None => {
            ui.label(RichText::new(format!("{} is too long for {} MB: at most about {:.0} minutes fit.", fmt_time(secs), bytes / 1_000_000, (export::longest(bytes) / 60.0).floor())).color(REC_RED));
            weak(ui, "Select a part on the timeline and export only that, or choose another size.".into());
        }
    }
}

impl App {
    /// The first row of the export window: what CamTux brings, and people's
    /// own.
    pub(super) fn export_presets_ui(&mut self, ui: &mut egui::Ui) {
        let Some(d) = &self.export_dialog else { return };
        let mut others = vec![("My own settings", d.preset.is_none())];
        others.extend(export::Preset::ALL.map(|p| (p.label(), d.preset == Some(p))));
        let r = presets::row(ui, "export-preset", &mut self.export_presets, &mut self.export_naming, d, &others, "For the school website");
        self.presets_said(r.said);
        let Some(d) = &mut self.export_dialog else { return };
        if let Some(i) = r.other {
            d.preset = i.checked_sub(1).map(|i| export::Preset::ALL[i]);
            self.export_presets.leave();
        } else if let Some(n) = r.wear {
            self.export_presets.apply(&n, d);
        }
    }

    /// No larger than…
    pub(super) fn fit_ui(&mut self, ui: &mut egui::Ui) {
        let Some(d) = &mut self.export_dialog else { return };
        ui.horizontal(|ui| {
            let mut on = d.fit_mb > 0;
            if ui.checkbox(&mut on, "No larger than").on_hover_text("For places that refuse larger files: mail, a school's website, a chat").changed() {
                d.fit_mb = if on { 25 } else { 0 };
            }
            if on {
                ui.add(theme::num(&mut d.fit_mb).range(1..=100_000).suffix(" MB").update_while_editing(false));
            }
        });
        if d.fit_mb > 0 {
            let p = &self.project;
            let secs = if d.only_range { self.range.map_or(p.duration(), |r| r.1 - r.0) } else { p.duration() };
            fits(ui, p, secs, d.fit_mb as u64 * 1_000_000);
        }
    }

    /// How the video looks as a tall one, at the playhead.
    fn tall_shot(&mut self, ui: &mut egui::Ui, f: export::Framing) {
        const SIZE: egui::Vec2 = egui::vec2(135.0, 240.0);
        let want = (f, self.playhead);
        let s = &mut self.tall_shot;
        if let Some((what, rx)) = &s.making {
            match rx.try_recv() {
                Ok(img) => {
                    s.of = Some(*what);
                    s.tex = Some(ui.ctx().load_texture("tall", img, egui::TextureOptions::LINEAR));
                    s.making = None;
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    s.of = Some(*what);
                    s.making = None;
                }
                Err(_) => {}
            }
        }
        if s.of != Some(want) && s.making.is_none() {
            let (tx, rx) = channel();
            let (p, ctx) = (self.project.clone(), ui.ctx().clone());
            std::thread::spawn(move || {
                let q = export::upright(&p, f);
                let pm = crate::render::Renderer::new(false).render(&q, want.1, SIZE.x as u32 * 2);
                let _ = tx.send(egui::ColorImage::from_rgba_premultiplied([pm.width() as usize, pm.height() as usize], pm.data()));
                ctx.request_repaint();
            });
            s.making = Some((want, rx));
        }
        let (r, _) = ui.allocate_exact_size(SIZE, egui::Sense::hover());
        ui.painter().rect_filled(r, 6.0, Color32::BLACK);
        match &s.tex {
            Some(t) => {
                ui.painter().image(t.id(), r, egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), Color32::WHITE);
            }
            None => {
                ui.put(egui::Rect::from_center_size(r.center(), egui::vec2(24.0, 24.0)), egui::Spinner::new());
            }
        }
        ui.painter().rect_stroke(r, 6.0, egui::Stroke::new(1.0, theme::LINE), egui::StrokeKind::Outside);
    }

    /// What a ready-made export comes to, and what there is to choose.
    pub(super) fn preset_ui(&mut self, ui: &mut egui::Ui, ready: export::Preset) {
        let Some(d) = &self.export_dialog else { return };
        let (mut f, p) = (d.framing, &self.project);
        let secs = if d.only_range { self.range.map_or(p.duration(), |r| r.1 - r.0) } else { p.duration() };
        let weak = |ui: &mut egui::Ui, s: String| {
            ui.label(RichText::new(s).weak());
        };
        match ready {
            export::Preset::YouTube1080 | export::Preset::YouTube4K => {
                let k = ready.plan(p, f).2;
                let even = |v: u32| (v as f32 * k / 2.0).round() as u32 * 2;
                ui.label(format!("{} × {}, {} frames per second", even(p.width), even(p.height), p.fps));
                weak(ui, "High quality H.264, and the loudness YouTube plays at (−14 LUFS). YouTube compresses it again, so it gets a good original.".into());
                if k > 1.01 {
                    weak(ui, format!("Your project is {} × {}: texts and shapes get sharper, recordings only larger. (YouTube shows 4K videos in better quality.)", p.width, p.height));
                }
            }
            export::Preset::Discord10 | export::Preset::Discord25 => fits(ui, p, secs, ready.limit().unwrap_or(0)),
            export::Preset::Vertical => {
                let tall = p.width as f32 / p.height as f32 <= 0.57;
                ui.horizontal_top(|ui| {
                    self.tall_shot(ui, f);
                    ui.add_space(8.0);
                    ui.vertical(|ui| {
                        ui.label("1080 × 1920, for Shorts, Reels and TikTok");
                        if tall {
                            weak(ui, "Your project is upright already.".into());
                            return;
                        }
                        ui.add_space(6.0);
                        ui.radio_value(&mut f.fill, true, "Fill the screen");
                        ui.add_enabled_ui(f.fill, |ui| {
                            ui.horizontal(|ui| {
                                ui.label("Left");
                                ui.spacing_mut().slider_width = 110.0;
                                ui.add(egui::Slider::new(&mut f.at, 0.0..=1.0).show_value(false));
                                ui.label("right");
                            });
                            if ui.button("Centre").clicked() {
                                f.at = 0.5;
                            }
                        });
                        ui.add_space(6.0);
                        ui.radio_value(&mut f.fill, false, "All of the picture");
                        weak(ui, "with a blurred copy above and below".into());
                        ui.add_space(6.0);
                        weak(ui, "Texts, captions and logos move into the picture. This is how it looks at the playhead.".into());
                    });
                });
            }
        }
        if let Some(d) = &mut self.export_dialog {
            d.framing = f;
        }
    }

    pub fn open_export_dialog(&mut self) {
        // (while others are being made, this one waits for its turn)
        if !self.exporting() {
            self.forget_exports();
        }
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
            (d.only_range, d.by_markers) = (false, false);
            d.others.clear();
            d.preset = d.preset.filter(|_| !audio_only);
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
            short: None,
            fit_mb: 0,
            only_range: false,
            normalize: false,
            lufs: -14.0,
            preset: None,
            framing: Default::default(),
            engines: Default::default(),
            by_markers: false,
            others: vec![],
        });
    }
}
