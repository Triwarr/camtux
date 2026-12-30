//! Ready-made effects: tiles that are dragged onto a clip, or clicked for the
//! clip that is selected. They set what Properties shows, nothing else.

use crate::app::{ACCENT, App};
use crate::model::{AudioFx, Id, Look};
use crate::panels::section;
use eframe::egui::{self, Color32, RichText, Sense, vec2};

/// Colours of a picture: brightness, contrast, saturation, temperature,
/// vignette, and the wheels (lift, gamma, gain).
struct Colours(f32, f32, f32, f32, f32, [f32; 3], [f32; 3], [f32; 3]);

const NO: [f32; 3] = [0.0; 3];
const ONE: [f32; 3] = [1.0; 3];

const COLOURS: [(&str, Colours); 18] = [
    ("Original", Colours(0.0, 1.0, 1.0, 0.0, 0.0, NO, ONE, ONE)),
    ("Vivid", Colours(0.02, 1.15, 1.35, 0.0, 0.0, NO, ONE, ONE)),
    ("Warm", Colours(0.02, 1.05, 1.1, 0.55, 0.0, NO, ONE, ONE)),
    ("Cool", Colours(0.0, 1.05, 0.95, -0.55, 0.0, NO, ONE, ONE)),
    ("Vintage", Colours(0.05, 0.85, 0.6, 0.45, 0.45, NO, ONE, ONE)),
    ("Noir", Colours(-0.03, 1.4, 0.0, 0.0, 0.5, NO, ONE, ONE)),
    ("Faded", Colours(0.08, 0.75, 0.8, 0.0, 0.0, NO, ONE, ONE)),
    ("Silver", Colours(0.04, 1.1, 0.0, 0.0, 0.0, NO, ONE, ONE)),
    ("Sepia", Colours(0.05, 0.95, 0.15, 0.0, 0.25, NO, ONE, [1.9, 0.95, 0.0])),
    ("Teal and orange", Colours(0.0, 1.12, 1.15, 0.0, 0.1, [-0.03, 0.01, 0.05], ONE, [1.12, 1.0, 0.86])),
    ("Golden hour", Colours(0.04, 1.02, 1.15, 0.35, 0.2, NO, ONE, [1.1, 1.0, 0.85])),
    ("Moonlight", Colours(-0.08, 1.1, 0.6, -0.5, 0.4, [0.0, 0.0, 0.05], ONE, [0.85, 0.95, 1.12])),
    ("Forest", Colours(-0.02, 1.08, 1.05, 0.0, 0.2, NO, [0.95, 1.08, 0.95], [0.95, 1.05, 0.92])),
    ("Rose", Colours(0.04, 0.95, 1.05, 0.1, 0.0, [0.03, 0.0, 0.02], ONE, [1.08, 0.94, 1.0])),
    ("Pastel", Colours(0.12, 0.72, 0.85, 0.05, 0.0, NO, ONE, ONE)),
    ("Punchy", Colours(-0.02, 1.4, 1.25, 0.0, 0.15, NO, ONE, ONE)),
    ("Old film", Colours(0.03, 0.9, 0.45, 0.25, 0.65, [0.05, 0.03, 0.01], ONE, [1.02, 0.98, 0.88])),
    ("Neon", Colours(-0.05, 1.3, 1.6, -0.15, 0.3, [0.02, -0.02, 0.05], ONE, [1.05, 0.92, 1.15])),
];

/// The other ones for pictures.
const STYLES: [&str; 6] = ["Rounded corners", "Border", "Drop shadow", "Camera bubble", "Green screen", "Blurred sides"];
const SOUNDS: [(&str, &str); 6] = [
    ("Remove noise", "Hum, fans and hiss go to the background"),
    ("Even volume", "Quiet parts louder, loud parts quieter"),
    ("Compressor", "Closer and fuller, like on the radio"),
    ("Podcast voice", "All three, and a little more depth"),
    ("Both sides", "Mono: the same on the left and on the right"),
    ("Plain sound", "Takes all of these away again"),
];

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Effect {
    Colours(usize),
    Style(usize),
    Sound(usize),
}

impl Effect {
    pub fn name(self) -> &'static str {
        match self {
            Effect::Colours(i) => COLOURS[i].0,
            Effect::Style(i) => STYLES[i],
            Effect::Sound(i) => SOUNDS[i].0,
        }
    }

    fn picture(self, l: &mut Look) {
        match self {
            Effect::Colours(i) => {
                let c = &COLOURS[i].1;
                (l.brightness, l.contrast, l.saturation, l.temperature, l.vignette) = (c.0, c.1, c.2, c.3, c.4);
                (l.lift, l.gamma, l.gain) = (c.5, c.6, c.7);
            }
            Effect::Style(0) => l.corner = 24.0,
            Effect::Style(1) => (l.border, l.border_color) = (6.0, [255; 4]),
            Effect::Style(2) => l.shadow = 30.0,
            Effect::Style(3) => (l.corner, l.border, l.border_color, l.shadow) = (500.0, 6.0, [255; 4], 24.0),
            Effect::Style(4) => l.chroma = true,
            Effect::Style(_) => l.blur_fill = true,
            Effect::Sound(_) => {}
        }
    }

    fn sound(self, fx: &mut AudioFx) {
        match self {
            Effect::Sound(0) => fx.noise_reduction = true,
            Effect::Sound(1) => fx.leveling = true,
            Effect::Sound(2) => fx.compressor = true,
            Effect::Sound(3) => *fx = AudioFx { noise_reduction: true, leveling: true, compressor: true, bass: 2.0, ..*fx },
            Effect::Sound(4) => fx.mono = true,
            Effect::Sound(_) => *fx = AudioFx::default(),
            _ => {}
        }
    }
}

/// Something with sky, land, skin and a white wall in it, to see colours on.
fn sample() -> tiny_skia::Pixmap {
    const W: u32 = 128;
    const H: u32 = 72;
    let mut p = tiny_skia::Pixmap::new(W, H).expect("a small picture");
    for (i, px) in p.data_mut().as_chunks_mut::<4>().0.iter_mut().enumerate() {
        let (x, y) = ((i as u32 % W) as f32 / W as f32, (i as u32 / W) as f32 / H as f32);
        let hill = 0.62 - 0.16 * (x * 5.0).sin() * (1.0 - x * 0.5);
        let sun = ((x - 0.78).powi(2) * 3.2 + (y - 0.24).powi(2)).sqrt();
        let c = if (x - 0.3).powi(2) * 3.2 + (y - 0.52).powi(2) < 0.021 {
            [226.0, 172.0, 138.0]
        } else if (0.16..0.44).contains(&x) && y > 0.68 {
            [206.0, 62.0, 58.0]
        } else if y > hill {
            let k = 1.0 - (y - hill) * 0.9;
            [86.0 * k, 142.0 * k, 68.0 * k]
        } else if sun < 0.09 {
            [255.0, 240.0, 196.0]
        } else {
            [92.0 + 120.0 * y, 158.0 + 60.0 * y, 226.0]
        };
        *px = [c[0] as u8, c[1] as u8, c[2] as u8, 255];
    }
    p
}

fn tile_picture(e: Effect) -> egui::ColorImage {
    let mut look = Look::default();
    let pic = sample();
    // (sizes for a whole video: small ones for a small picture)
    e.picture(&mut look);
    if let Effect::Style(i) = e {
        look.corner = if i == 3 { 500.0 } else { look.corner / 2.0 };
        look.border = look.border.min(3.0);
        look.shadow = look.shadow.min(8.0);
        look.chroma = false;
        look.blur_fill = false;
    }
    let out = crate::render::sample(&pic, &look, matches!(e, Effect::Style(_)));
    egui::ColorImage::from_rgba_premultiplied([out.width() as usize, out.height() as usize], out.data())
}

impl App {
    /// Why this clip can't take the effect, if it can't.
    pub fn effect_refused(&self, e: Effect, id: Id) -> Option<&'static str> {
        let c = self.project.clip(id)?;
        if self.project.is_locked(id) {
            return Some("That track is locked");
        }
        let m = c.media_id().and_then(|m| self.project.media(m));
        match e {
            Effect::Sound(_) if !m.is_some_and(|m| m.has_audio) || c.mute_audio => Some("That effect needs a clip with sound"),
            Effect::Colours(_) | Effect::Style(_) if !m.is_some_and(|m| m.has_video()) || c.hide_video => Some("That effect needs a video or a picture"),
            _ => None,
        }
    }

    /// Who gets it when it is meant for this clip: that one, or, when it
    /// can't take it, what was recorded with it. (The picture of a recording
    /// has its sound on another track.)
    pub fn effect_for(&self, e: Effect, id: Id) -> Vec<Id> {
        // (a locked, silent or hidden one can take it, but not now: that is no
        // reason to give it to another)
        let m = self.project.clip(id).and_then(|c| c.media_id()).and_then(|m| self.project.media(m));
        let kind = match e {
            Effect::Sound(_) => m.is_some_and(|m| m.has_audio),
            _ => m.is_some_and(|m| m.has_video()),
        };
        if kind || self.moves_alone(id) {
            return vec![id];
        }
        let with: Vec<Id> = self.project.linked(id).into_iter().filter(|o| self.effect_refused(e, *o).is_none()).collect();
        if with.is_empty() { vec![id] } else { with }
    }

    /// Give it to these clips, as far as they can take it.
    pub fn apply_effect(&mut self, e: Effect, ids: &[Id]) {
        let mut why = None;
        let mut n = 0;
        let mut all: Vec<Id> = vec![];
        for id in ids.iter().flat_map(|id| self.effect_for(e, *id)) {
            if !all.contains(&id) {
                all.push(id);
            }
        }
        for id in &all {
            match self.effect_refused(e, *id) {
                Some(w) => why = Some(w),
                None => {
                    if let Some(c) = self.project.clip_mut(*id) {
                        e.picture(&mut c.look);
                        e.sound(&mut c.audio_fx);
                        n += 1;
                    }
                }
            }
        }
        self.say_again();
        self.status = match (n, why) {
            (0, Some(w)) => w.into(),
            (0, None) => "Select a clip first, or drag the effect onto one".into(),
            (1, _) => format!("{}: applied", e.name()),
            (n, _) => format!("{}: applied to {n} clips", e.name()),
        };
    }

    pub fn picture_effects(&mut self, ui: &mut egui::Ui) {
        section(ui, "Colour styles");
        ui.label(RichText::new("Drag one onto a clip, or click it for the selected clips. Properties › Colour has the exact values.").weak().small());
        self.effect_tiles(ui, (0..COLOURS.len()).map(Effect::Colours));
        section(ui, "Frames");
        self.effect_tiles(ui, (0..STYLES.len()).map(Effect::Style));
    }

    pub fn sound_effects(&mut self, ui: &mut egui::Ui) {
        section(ui, "Sound effects");
        ui.label(RichText::new("Drag one onto a clip with sound, or click it for the selected clips.").weak().small());
        ui.horizontal_wrapped(|ui| {
            for (i, s) in SOUNDS.iter().enumerate() {
                let r = ui.add(egui::Button::new(s.0).sense(Sense::click_and_drag()));
                self.effect_used(&r, Effect::Sound(i));
                r.on_hover_text(s.1);
            }
        });
    }

    fn effect_used(&mut self, r: &egui::Response, e: Effect) {
        crate::timeline::drag_tile(r, e.name(), || crate::timeline::DragNew::Effect(e));
        if r.clicked() {
            let ids = self.selection();
            self.apply_effect(e, &ids);
        }
    }

    fn effect_tiles(&mut self, ui: &mut egui::Ui, all: impl Iterator<Item = Effect>) {
        let avail = ui.available_width().max(120.0);
        let cols = ((avail + 6.0) / 92.0).floor().max(2.0);
        let w = ((avail - 6.0 * (cols - 1.0)) / cols - 0.5).clamp(60.0, 130.0);
        let size = vec2(w, w * 9.0 / 16.0);
        ui.horizontal_wrapped(|ui| {
            ui.set_max_width(avail);
            ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
            for e in all {
                let (rect, r) = ui.allocate_exact_size(vec2(size.x, size.y + 17.0), Sense::click_and_drag());
                self.effect_used(&r, e);
                let pic = egui::Rect::from_min_size(rect.min, size);
                let p = ui.painter_at(rect);
                let tex = self.effect_tex.entry(e.name()).or_insert_with(|| ui.ctx().load_texture(e.name(), tile_picture(e), egui::TextureOptions::LINEAR)).id();
                if matches!(e, Effect::Style(_)) {
                    p.rect_filled(pic, 4.0, crate::theme::BG3);
                }
                p.image(tex, pic, egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), Color32::WHITE);
                p.rect_stroke(pic, 4.0, egui::Stroke::new(1.0, if r.hovered() { ACCENT } else { crate::theme::LINE }), egui::StrokeKind::Inside);
                p.text(egui::pos2(rect.center().x, pic.bottom() + 2.0), egui::Align2::CENTER_TOP, e.name(), egui::FontId::proportional(11.0), crate::theme::MUTED);
            }
        });
    }
}

/// The colour styles as buttons, for Properties.
pub fn colour_buttons(ui: &mut egui::Ui, l: &mut Look) {
    ui.horizontal_wrapped(|ui| {
        for (i, c) in COLOURS.iter().enumerate() {
            if ui.button(c.0).clicked() {
                Effect::Colours(i).picture(l);
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn styles_change_colours_only() {
        let mut l = Look { corner: 7.0, crop: [1.0; 4], ..Default::default() };
        let was = l.clone();
        Effect::Colours(1).picture(&mut l);
        assert_eq!((l.brightness, l.contrast, l.saturation), (0.02, 1.15, 1.35));
        for i in 0..COLOURS.len() {
            Effect::Colours(i).picture(&mut l);
            assert!(l.corner == 7.0 && l.crop == [1.0; 4]);
        }
        // "Original" takes any of them away again
        Effect::Colours(0).picture(&mut l);
        assert_eq!(l, was);
        // every tile shows something of its own
        let mut seen = vec![];
        for e in (0..COLOURS.len()).map(Effect::Colours).chain((0..4).map(Effect::Style)) {
            let t = tile_picture(e);
            assert!(!seen.contains(&t), "{e:?}");
            seen.push(t);
        }
        let mut fx = AudioFx { bass: 5.0, ..Default::default() };
        Effect::Sound(3).sound(&mut fx);
        assert!(fx.noise_reduction && fx.leveling && fx.compressor);
        Effect::Sound(5).sound(&mut fx);
        assert_eq!(fx, AudioFx::default());
    }
}
