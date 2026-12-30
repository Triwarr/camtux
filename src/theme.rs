//! CamTux "Midnight" theme: palette, fonts and a few styled building blocks.

use eframe::egui::{self, Color32, CornerRadius, FontFamily, FontId, RichText, Stroke, TextStyle, vec2};

pub const BG0: Color32 = Color32::from_rgb(13, 14, 18); // deepest: canvas surround, ruler
pub const BG1: Color32 = Color32::from_rgb(21, 23, 29); // panels
pub const BG2: Color32 = Color32::from_rgb(29, 32, 40); // cards, inputs
pub const BG3: Color32 = Color32::from_rgb(40, 44, 55); // hover
pub const LINE: Color32 = Color32::from_rgb(43, 47, 58);
pub const TEXT: Color32 = Color32::from_rgb(226, 229, 236);
pub const MUTED: Color32 = Color32::from_rgb(132, 138, 154);
pub const ACCENT: Color32 = Color32::from_rgb(56, 189, 164);
pub const ACCENT_DIM: Color32 = Color32::from_rgb(24, 74, 66);
pub const REC: Color32 = Color32::from_rgb(232, 72, 72);

/// Track tag colours, cycled per track.
pub const TRACK_TAGS: [Color32; 6] = [
    Color32::from_rgb(86, 150, 240),
    Color32::from_rgb(56, 189, 164),
    Color32::from_rgb(232, 170, 72),
    Color32::from_rgb(200, 110, 230),
    Color32::from_rgb(240, 110, 110),
    Color32::from_rgb(130, 200, 90),
];

/// Use the desktop's sans-serif font for the interface when one is found,
/// keeping egui's built-in fonts as fallback (they carry the icon glyphs).
fn load_ui_font(ctx: &egui::Context) {
    let mut defs = egui::FontDefinitions::default();
    #[cfg(windows)]
    {
        if let Some(bytes) = crate::text::windows_font("Segoe UI").and_then(|(p, _)| std::fs::read(p).ok()) {
            defs.font_data.insert("ui".into(), std::sync::Arc::new(egui::FontData::from_owned(bytes)));
            defs.families.entry(FontFamily::Proportional).or_default().insert(0, "ui".into());
        }
        // symbols the interface uses (✦ ➚ ⌖ ♫ ◉ …) that neither Segoe UI
        // nor egui's own fonts have
        if let Some(bytes) = crate::text::windows_font("Segoe UI Symbol").and_then(|(p, _)| std::fs::read(p).ok()) {
            defs.font_data.insert("symbols".into(), std::sync::Arc::new(egui::FontData::from_owned(bytes)));
            for fam in [FontFamily::Proportional, FontFamily::Monospace] {
                defs.families.entry(fam).or_default().push("symbols".into());
            }
        }
    }
    #[cfg(target_os = "macos")]
    {
        // the system's own font, in the shape made for small text
        if let Ok(bytes) = std::fs::read("/System/Library/Fonts/SFNS.ttf") {
            let tweak = egui::FontTweak { coords: egui::epaint::text::VariationCoords::new([(b"opsz", 20.0), (b"wght", 460.0)]), ..Default::default() };
            defs.font_data.insert("ui".into(), std::sync::Arc::new(egui::FontData::from_owned(bytes).tweak(tweak)));
            defs.families.entry(FontFamily::Proportional).or_default().insert(0, "ui".into());
        }
        // symbols the interface uses (✦ ➚ ⌖ ♫ ◉ …); without these macOS
        // answers with its font of placeholder boxes
        for (name, file) in [("dingbats", "ZapfDingbats.ttf"), ("symbols", "Apple Symbols.ttf")] {
            if let Ok(bytes) = std::fs::read(std::path::Path::new("/System/Library/Fonts").join(file)) {
                defs.font_data.insert(name.into(), std::sync::Arc::new(egui::FontData::from_owned(bytes)));
                for fam in [FontFamily::Proportional, FontFamily::Monospace] {
                    defs.families.entry(fam).or_default().push(name.into());
                }
            }
        }
    }
    #[cfg(target_os = "linux")]
    for fam in ["Inter:medium", "Inter", "Cantarell", "Noto Sans", "Fira Sans", "DejaVu Sans"] {
        let Ok(out) = crate::proc::command("fc-match").args(["-f", "%{family}\n%{file}", "--", fam]).output() else { continue };
        let s = String::from_utf8_lossy(&out.stdout).to_string();
        let mut lines = s.lines();
        let (Some(found), Some(file)) = (lines.next(), lines.next()) else { continue };
        let wanted = fam.split(':').next().unwrap_or(fam);
        if !found.to_lowercase().contains(&wanted.to_lowercase()) {
            continue; // fontconfig substituted something else; try the next one
        }
        if !(file.ends_with(".ttf") || file.ends_with(".otf")) {
            continue;
        }
        if let Ok(bytes) = std::fs::read(file) {
            defs.font_data.insert("ui".into(), std::sync::Arc::new(egui::FontData::from_owned(bytes)));
            defs.families.entry(FontFamily::Proportional).or_default().insert(0, "ui".into());
            break;
        }
    }
    ctx.set_fonts(defs);
}

pub fn apply(ctx: &egui::Context) {
    load_ui_font(ctx);
    // always the dark look: following a light system theme (Windows' default)
    // would put dark text on CamTux's dark panels
    ctx.set_theme(egui::ThemePreference::Dark);
    ctx.set_visuals(egui::Visuals::dark());
    ctx.global_style_mut(|s| {
        s.text_styles = [
            (TextStyle::Heading, FontId::new(17.0, FontFamily::Proportional)),
            (TextStyle::Body, FontId::new(13.5, FontFamily::Proportional)),
            (TextStyle::Button, FontId::new(13.5, FontFamily::Proportional)),
            (TextStyle::Small, FontId::new(11.0, FontFamily::Proportional)),
            (TextStyle::Monospace, FontId::new(12.5, FontFamily::Monospace)),
        ]
        .into();
        s.spacing.item_spacing = vec2(8.0, 7.0);
        s.spacing.button_padding = vec2(10.0, 5.0);
        s.spacing.interact_size.y = 26.0;
        s.spacing.slider_width = 108.0;
        // scrollbars are there whenever there is something to scroll
        // (beside what they scroll, not on top of it)
        s.spacing.scroll = egui::style::ScrollStyle {
            floating: true,
            bar_width: 7.0,
            floating_width: 7.0,
            floating_allocated_width: 12.0,
            handle_min_length: 28.0,
            foreground_color: true,
            dormant_background_opacity: 0.5,
            active_background_opacity: 0.5,
            interact_background_opacity: 0.7,
            dormant_handle_opacity: 0.4,
            active_handle_opacity: 0.4,
            interact_handle_opacity: 0.75,
            ..egui::style::ScrollStyle::solid()
        };
        s.spacing.window_margin = egui::Margin::same(14);
        s.spacing.menu_margin = egui::Margin::same(8);

        let v = &mut s.visuals;
        let r = CornerRadius::same(7);
        v.override_text_color = None;
        v.panel_fill = BG1;
        v.window_fill = BG2;
        v.window_stroke = Stroke::new(1.0, LINE);
        v.window_corner_radius = CornerRadius::same(12);
        v.menu_corner_radius = CornerRadius::same(10);
        v.window_shadow = egui::Shadow { offset: [0, 10], blur: 30, spread: 0, color: Color32::from_black_alpha(140) };
        v.popup_shadow = egui::Shadow { offset: [0, 6], blur: 18, spread: 0, color: Color32::from_black_alpha(120) };
        v.extreme_bg_color = BG0;
        v.faint_bg_color = BG2;
        v.selection.bg_fill = ACCENT_DIM;
        v.selection.stroke = Stroke::new(1.0, ACCENT);
        v.hyperlink_color = ACCENT;
        v.slider_trailing_fill = true;
        v.handle_shape = egui::style::HandleShape::Circle;

        let w = &mut v.widgets;
        w.noninteractive.bg_fill = BG1;
        w.noninteractive.weak_bg_fill = BG1;
        w.noninteractive.bg_stroke = Stroke::new(1.0, LINE);
        w.noninteractive.fg_stroke = Stroke::new(1.0, TEXT);
        w.noninteractive.corner_radius = r;

        // (tick boxes and slider rails: they must stand out on a window too)
        w.inactive.bg_fill = Color32::from_rgb(66, 72, 89);
        w.inactive.weak_bg_fill = BG2;
        w.inactive.bg_stroke = Stroke::new(1.0, LINE);
        w.inactive.fg_stroke = Stroke::new(1.0, TEXT);
        w.inactive.corner_radius = r;

        w.hovered.bg_fill = BG3;
        w.hovered.weak_bg_fill = BG3;
        w.hovered.bg_stroke = Stroke::new(1.0, Color32::from_rgb(70, 76, 92));
        w.hovered.fg_stroke = Stroke::new(1.5, Color32::WHITE);
        w.hovered.corner_radius = r;
        w.hovered.expansion = 0.0;

        w.active.bg_fill = ACCENT_DIM;
        w.active.weak_bg_fill = ACCENT_DIM;
        w.active.bg_stroke = Stroke::new(1.0, ACCENT);
        w.active.fg_stroke = Stroke::new(1.5, Color32::WHITE);
        w.active.corner_radius = r;
        w.active.expansion = 0.0;

        w.open.bg_fill = BG3;
        w.open.weak_bg_fill = BG3;
        w.open.corner_radius = r;
    });
}

/// Small uppercase section heading with a hairline under it.
pub fn section(ui: &mut egui::Ui, title: &str) {
    ui.add_space(10.0);
    ui.label(RichText::new(title.to_uppercase()).size(10.5).strong().color(MUTED).extra_letter_spacing(0.8));
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), egui::Sense::hover());
    ui.painter().rect_filled(r, 0.0, LINE);
    ui.add_space(4.0);
}

/// Primary (accent) button.
pub fn primary(text: &str) -> egui::Button<'static> {
    egui::Button::new(RichText::new(text.to_string()).strong().color(Color32::from_rgb(8, 22, 20))).fill(ACCENT).corner_radius(8)
}

/// Record button.
pub fn record(text: String) -> egui::Button<'static> {
    egui::Button::new(RichText::new(text).strong().color(Color32::WHITE)).fill(REC).corner_radius(8)
}

/// Vertical tool-rail button: big icon with a small label underneath.
/// `height`: 46 at its best; lower ones have a smaller icon.
pub fn rail_button(ui: &mut egui::Ui, icon: &str, label: &str, selected: bool, height: f32) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(64.0, height), egui::Sense::click());
    let k = (height / 46.0).min(1.0);
    let p = ui.painter();
    let hovered = resp.hovered();
    if selected {
        p.rect_filled(rect.shrink2(vec2(0.0, 1.0)), 9.0, ACCENT_DIM);
        p.rect_filled(egui::Rect::from_min_size(rect.left_top() + vec2(0.0, 12.0), vec2(3.0, rect.height() - 24.0)), 2.0, ACCENT);
    } else if hovered {
        p.rect_filled(rect.shrink2(vec2(0.0, 1.0)), 9.0, BG2);
    }
    let col = if selected { ACCENT } else if hovered { TEXT } else { Color32::from_rgb(160, 166, 182) };
    p.text(rect.center() - vec2(0.0, 6.5 * k), egui::Align2::CENTER_CENTER, icon, FontId::proportional(17.0 * k.sqrt()), col);
    p.text(rect.center() + vec2(0.0, 12.0 * k), egui::Align2::CENTER_CENTER, label, FontId::proportional(11.5), if selected || hovered { Color32::WHITE } else { Color32::from_rgb(186, 192, 206) });
    resp
}

/// A number to drag or type. What is typed counts when it's finished (Enter,
/// Tab, a click elsewhere); Esc leaves the old value.
pub fn num<N: egui::emath::Numeric>(v: &mut N) -> egui::DragValue<'_> {
    egui::DragValue::new(v).update_while_editing(false)
}

/// How loud something is: 0 to 400 %, with 100 % in the middle (the slider
/// holds on to it a little).
pub fn volume(ui: &mut egui::Ui, v: &mut f32) -> egui::Response {
    let there = |v: f64| if v <= 1.0 { v } else { 1.0 + (v - 1.0) / 3.0 };
    let back = |p: f64| if p <= 1.0 { p } else { 1.0 + (p - 1.0) * 3.0 };
    let mut at = there(*v as f64);
    let r = ui.add(
        egui::Slider::new(&mut at, 0.0..=2.0)
            .update_while_editing(false)
            .custom_formatter(move |p, _| format!("{:.0} %", back(p) * 100.0))
            .custom_parser(move |s| s.trim().trim_end_matches('%').trim().replace(',', ".").parse::<f64>().ok().map(|x| there(x / 100.0))),
    );
    if r.changed() {
        if r.dragged() && (at - 1.0).abs() < 0.025 {
            at = 1.0;
        }
        *v = back(at) as f32;
    }
    r
}

/// A slider whose number follows the same rule.
pub fn slider<N: egui::emath::Numeric>(v: &mut N, range: std::ops::RangeInclusive<N>) -> egui::Slider<'_> {
    egui::Slider::new(v, range).update_while_editing(false)
}
