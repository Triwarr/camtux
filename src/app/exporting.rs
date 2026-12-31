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
    /// (Up to 0.18 a ready-made one was something apart. See `tidy`.)
    #[serde(default, skip_serializing)]
    pub preset: Option<export::Preset>,
    /// The ready-made one these settings began as.
    #[serde(default)]
    pub from: Option<export::Preset>,
    /// A tall video, 9:16, whatever the project is; `framing` says how.
    #[serde(default)]
    pub upright: bool,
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
    /// With the settings of a ready-made one. (Those that have nothing to do
    /// with it stay.)
    pub fn made_for(&self, p: export::Preset) -> Self {
        use export::Preset::*;
        let mb = |b: u64| (b / 1_000_000) as u32;
        let (crf, short) = match p {
            YouTube1080 => (18, Some(1080)),
            YouTube4K => (18, Some(2160)),
            Vertical => (19, None),
            Discord10 | Discord25 => (self.crf, None),
        };
        // (as loud as those places play everything)
        ExportDialog { kind: 0, crf, short, scale: if p == Vertical { 1.0 } else { self.scale }, fit_mb: p.limit().map_or(0, mb), normalize: true, lufs: -14.0, preset: None, from: Some(p), upright: p == Vertical, ..self.clone() }
    }
    /// Is it still what it began as?
    pub fn as_it_came(&self) -> bool {
        self.from.is_some_and(|p| self.made_for(p) == *self)
    }
    /// What is exported: the project as it is, or as a tall one.
    pub fn shape(&self, p: &Project) -> Project {
        if self.upright && self.kind <= 2 { export::upright(p, self.framing) } else { p.clone() }
    }
    /// How large a video of this project gets (1: as it is).
    pub fn size(&self, p: &Project) -> f32 {
        match self.kind {
            2 => self.gif_scale,
            _ => self.short.map_or(self.scale, |s| s as f32 / p.width.min(p.height).max(1) as f32),
        }
    }
    pub fn kind(&self) -> ExportKind {
        match self.kind {
            0 if self.fit_mb > 0 => ExportKind::Fit { bytes: self.fit_mb as u64 * 1_000_000, most: self.short.unwrap_or(0) },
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

/// An empty project of the same size.
fn only_size(p: &Project) -> Project {
    Project { width: p.width, height: p.height, fps: p.fps, ..Default::default() }
}

/// What comes of a video that has to stay under so many bytes.
fn fits(ui: &mut egui::Ui, p: &Project, secs: f64, bytes: u64, most: u32) {
    let weak = |ui: &mut egui::Ui, s: String| {
        ui.label(RichText::new(s).weak());
    };
    match export::squeeze(p, secs, bytes, most) {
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
    pub(super) fn export_presets_ui(&mut self, ui: &mut egui::Ui, picture: bool) {
        let Some(d) = &self.export_dialog else { return };
        let changed = d.from.is_some() && !d.as_it_came();
        let mut others = vec![("My own settings", d.from.is_none())];
        if picture {
            others.extend(export::Preset::ALL.map(|p| (p.label(), d.from == Some(p))));
        }
        let own = d.from.is_none() && self.export_presets.now(d).is_none();
        let r = presets::row(ui, "export-preset", &mut self.export_presets, &mut self.export_naming, d, (&others, changed), "For the school website");
        self.presets_said(r.said);
        let Some(d) = &mut self.export_dialog else { return };
        // (they are there again when people come back from looking around, also
        // when they have just got a name)
        if own && (r.other.is_some_and(|i| i > 0) || r.wear.is_some() || self.export_presets.now(d).is_some()) {
            self.export_own = Some(d.clone());
        }
        if let Some(i) = r.other {
            match i.checked_sub(1) {
                Some(i) => *d = d.made_for(export::Preset::ALL[i]),
                None if own => {}
                None => {
                    if let Some(o) = &self.export_own {
                        presets::Keep::put_on(o, d);
                    }
                    d.from = None;
                }
            }
            self.export_presets.leave();
        } else if let Some(n) = r.wear {
            self.export_presets.apply(&n, d);
        }
    }

    /// No larger than…
    pub(super) fn fit_ui(&mut self, ui: &mut egui::Ui) {
        let Some(d) = &mut self.export_dialog else { return };
        // (one that can't be read is told about when it is its turn)
        if d.fit_mb > 0 {
            for f in &d.others {
                self.others.entry(f.clone()).or_insert_with(|| queue::other_project(f).map_or_else(|_| Default::default(), |p| (p.duration(), only_size(&p))));
            }
        }
        ui.horizontal(|ui| {
            let mut on = d.fit_mb > 0;
            if ui.checkbox(&mut on, "No larger than").on_hover_text("For places that refuse larger files: mail, a school's website, a chat").changed() {
                d.fit_mb = if on { 25 } else { 0 };
            }
            if on {
                ui.add(theme::num(&mut d.fit_mb).range(1..=100_000).suffix(" MB").update_while_editing(false));
                let name = |s: Option<u32>| s.map_or("the best size".to_string(), |s| if s == 2160 { "4K at most".into() } else { format!("{s}p at most") });
                egui::ComboBox::from_id_salt("fit-short").width(110.0).selected_text(name(d.short)).show_ui(ui, |ui| {
                    for s in [None, Some(2160), Some(1440), Some(1080), Some(720), Some(480)] {
                        ui.selectable_value(&mut d.short, s, name(s));
                    }
                });
            }
        });
        if d.fit_mb > 0 {
            // (each file gets that much: the longest one counts)
            let parts = if d.by_markers { queue::parts(&self.project) } else { vec![] };
            let part = parts.iter().map(|p| p.0.1 - p.0.0).reduce(f64::max);
            let secs = part.or(self.range.filter(|_| d.only_range).map(|r| r.1 - r.0)).unwrap_or(self.project.duration());
            let mut long = (secs, only_size(&self.project));
            if let Some(o) = d.others.iter().filter_map(|f| self.others.get(f)).max_by(|a, b| a.0.total_cmp(&b.0)).filter(|o| o.0 > secs) {
                ui.label(RichText::new("Every file gets that much. The longest of the other projects:").small().weak());
                long.clone_from(o);
            }
            let (secs, mut p) = long;
            if d.upright {
                (p.width, p.height) = (1080, 1920);
            }
            fits(ui, &p, secs, d.fit_mb as u64 * 1_000_000, d.short.unwrap_or(0));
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

    /// What there is to say about where it is for.
    pub(super) fn made_for_ui(&mut self, ui: &mut egui::Ui) {
        let Some(d) = &self.export_dialog else { return };
        let (p, k) = (&self.project, d.size(&self.project));
        if d.kind <= 1 && matches!(d.from, Some(export::Preset::YouTube1080 | export::Preset::YouTube4K)) {
            ui.label(RichText::new("YouTube compresses it again, so it gets a good original, as loud as YouTube plays everything.").weak());
            if k > 1.01 && !(d.kind == 0 && d.fit_mb > 0) {
                ui.label(RichText::new(format!("Your project is {} × {}: texts and shapes get sharper, recordings only larger. (YouTube shows 4K videos in better quality.)", p.width, p.height)).weak());
            }
        }
    }

    /// A tall one of a wide project.
    pub(super) fn upright_ui(&mut self, ui: &mut egui::Ui) {
        let Some(d) = &mut self.export_dialog else { return };
        if ui.checkbox(&mut d.upright, "Upright (9:16)").on_hover_text("1080 × 1920, for Shorts, Reels and TikTok, of any project").changed() && d.upright {
            (d.scale, d.short) = (1.0, None);
        }
        if !d.upright {
            return;
        }
        let (mut f, p) = (d.framing, &self.project);
        let weak = |ui: &mut egui::Ui, s: String| {
            ui.label(RichText::new(s).weak());
        };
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
        if let Some(d) = &mut self.export_dialog {
            d.framing = f;
        }
    }

    /// The window goes; what was chosen in it is there the next time.
    pub(super) fn close_export(&mut self) {
        // (only when something was chosen: a look at a project with nothing but
        // sound doesn't make everything an MP3)
        if let Some(d) = self.export_dialog.take()
            && self.export_was.take().is_some_and(|w| w != d)
        {
            self.last_export = Some(d);
            self.remember_settings();
        }
    }

    pub fn open_export_dialog(&mut self) {
        self.new_export_dialog();
        self.export_was.clone_from(&self.export_dialog);
    }

    fn new_export_dialog(&mut self) {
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
        self.export_naming = None;
        // (they may have been changed since)
        self.others.clear();
        let mut last = self.last_export.clone();
        if let Some(d) = &mut last {
            // (an older CamTux noted some things differently)
            let audio = d.kind >= EXPORT_MP3 && audio_only;
            if audio {
                d.preset = None;
            }
            presets::Keep::tidy(d);
        }
        if let Some(mut d) = last.filter(|d| d.kind < EXPORT_KINDS.len() && (!audio_only || d.kind >= EXPORT_MP3)) {
            (d.only_range, d.by_markers) = (false, false);
            d.others.clear();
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
            from: None,
            upright: false,
            framing: Default::default(),
            engines: Default::default(),
            by_markers: false,
            others: vec![],
        });
    }
}
