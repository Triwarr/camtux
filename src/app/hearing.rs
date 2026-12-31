//! How loud the microphone is, in the recording window: is it the right one,
//! and is it on? It is listened to while that window is open. Nothing of it
//! is kept.

use super::*;
use crate::record::Ear;
use std::time::Duration;

/// Nobody has spoken yet, or the microphone is off: say so after this long.
const PATIENCE: Duration = Duration::from_secs(4);
/// What a room sounds like when nobody speaks is louder than this. (An
/// amplitude: -66 dB.)
const NOTHING: f32 = 0.0005;
/// Louder than this is cut off, or nearly.
const TOO_LOUD: f32 = 0.95;

#[derive(Default)]
pub(super) struct Hearing {
    ear: Option<Ear>,
    /// It is being started. (Not on the window's thread: that can take long.)
    soon: Option<Receiver<Option<Ear>>>,
    /// Which microphone that is, and since when.
    of: Option<(String, Instant)>,
    /// How far the bar is (0..1), and when it was last moved.
    bar: f32,
    moved: Option<Instant>,
    /// When something was heard last, and when it was too loud.
    heard: Option<Instant>,
    loud: Option<Instant>,
    /// It gave up: try again then, and how often that was.
    again: Option<Instant>,
    tries: u32,
    came: bool,
}

/// How far a bar goes for this amplitude: from -60 dB to all there is.
fn far(level: f32) -> f32 {
    (1.0 + 20.0 * level.max(1e-6).log10() / 60.0).clamp(0.0, 1.0)
}

impl Hearing {
    /// Something came: how loud it was since the last time.
    fn note(&mut self, level: Option<f32>, now: Instant) {
        let past = self.moved.replace(now).map_or(0.0, |t| now.saturating_duration_since(t).as_secs_f32());
        // up at once, and down slowly: that's how it can be read
        self.bar = (self.bar - past * 0.9).max(0.0);
        let Some(l) = level else { return };
        self.came = true;
        self.bar = self.bar.max(far(l));
        if l > NOTHING {
            self.heard = Some(now);
        }
        if l >= TOO_LOUD {
            self.loud = Some(now);
        }
    }

    fn says(&self, now: Instant) -> Option<&'static str> {
        let (_, since) = self.of.as_ref()?;
        let long = |t: Instant| now.saturating_duration_since(t);
        if self.loud.is_some_and(|t| long(t) < Duration::from_secs(2)) {
            return Some("Too loud: move back, or turn it down.");
        }
        (long(self.heard.unwrap_or(*since)) > PATIENCE).then_some("Nothing is heard. Muted, or another one?")
    }

    pub(super) fn ui(&self, ui: &mut egui::Ui) {
        // (a computer that can't tell shows no bar rather than an empty one)
        if self.of.is_none() || !(self.came || self.ear.is_some()) {
            return;
        }
        let (r, resp) = ui.allocate_exact_size(egui::vec2(260.0, 8.0), egui::Sense::hover());
        let p = ui.painter();
        p.rect_filled(r, 3.0, theme::BG0);
        let col = match self.bar {
            b if b >= far(TOO_LOUD) => theme::REC,
            b if b >= far(0.5) => Color32::from_rgb(232, 176, 60),
            _ => theme::ACCENT,
        };
        let mut full = r;
        full.set_width(r.width() * self.bar);
        if full.width() >= 1.0 {
            p.rect_filled(full, 3.0, col);
        }
        resp.on_hover_text("How loud the microphone is now. Speak as you will in the recording: the bar goes well past the middle, but doesn't turn red. Nothing of this is kept.");
        let says = self.says(Instant::now());
        ui.set_max_width(260.0);
        // (always there, so that nothing below it moves)
        ui.label(RichText::new(says.unwrap_or("Say something: the bar shows how loud you are.")).small().color(if says.is_some() { Color32::from_rgb(232, 176, 60) } else { theme::MUTED }));
    }
}

fn listen(mic: &str, ctx: &egui::Context) -> Receiver<Option<Ear>> {
    let (tx, rx) = channel();
    let (mic, ctx) = (mic.to_string(), ctx.clone());
    let start = move || {
        let _ = tx.send(Ear::listen(&mic));
        ctx.request_repaint();
    };
    // (Linux ends a helper together with the thread that started it, and is
    // quick at starting one)
    if cfg!(target_os = "linux") {
        start();
    } else {
        std::thread::spawn(start);
    }
    rx
}

impl App {
    /// Listen as long as the recording window is open.
    pub(super) fn sync_hearing(&mut self, ctx: &egui::Context) {
        let away = ctx.input(|i| i.viewport().minimized) == Some(true);
        let mic = self.rec_settings.mic.as_ref().filter(|_| self.rec_dialog && !self.recording_busy() && !away && !cfg!(test));
        let h = &mut self.hearing;
        let Some(mic) = mic else {
            if h.of.is_some() {
                *h = Hearing::default();
            }
            return;
        };
        let now = Instant::now();
        if h.of.as_ref().is_none_or(|(m, _)| m != mic) {
            *h = Hearing { of: Some((mic.clone(), now)), soon: Some(listen(mic, ctx)), ..Default::default() };
        }
        if let Some(e) = h.soon.as_ref().and_then(|rx| rx.try_recv().ok()) {
            (h.ear, h.soon) = (e, None);
        }
        if h.ear.as_mut().is_some_and(|e| e.over()) {
            // (unplugged, or taken by another program)
            h.ear = None;
        }
        if h.ear.is_none() && h.soon.is_none() {
            // (after 2, 4, 8 … seconds)
            let wait = Duration::from_secs(2 << h.tries.min(4));
            if *h.again.get_or_insert(now + wait) <= now {
                h.again = None;
                h.tries += 1;
                h.soon = Some(listen(mic, ctx));
            }
        }
        let level = h.ear.as_ref().and_then(|e| e.level());
        h.note(level, now);
        ctx.request_repaint_after(Duration::from_millis(40));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bar_that_can_be_read() {
        // whispering, speaking and shouting are far apart
        assert!(far(0.0) == 0.0 && far(1.0) == 1.0);
        let [a, b, c] = [0.01, 0.1, 0.9].map(far);
        assert!(a > 0.3 && b > a + 0.3 && c > b + 0.25, "{a} {b} {c}");
        let t = Instant::now();
        let s = |x: f32| t + Duration::from_secs_f32(x);
        let mut h = Hearing { of: Some(("x".into(), t)), ..Default::default() };
        h.note(Some(0.1), s(0.1));
        let high = h.bar;
        // it goes down slowly, and up at once
        h.note(Some(0.0), s(0.2));
        assert!(h.bar < high && h.bar > high - 0.15);
        h.note(Some(0.1), s(0.25));
        assert_eq!(h.bar, high);
        // silence: it asks only after a while
        assert_eq!(h.says(s(3.0)), None);
        h.note(Some(0.0), s(6.0));
        assert!(h.says(s(6.0)).is_some_and(|x| x.starts_with("Nothing is heard")));
        h.note(Some(1.0), s(6.1));
        assert!(h.says(s(6.2)).is_some_and(|x| x.starts_with("Too loud")));
        assert_eq!(h.says(s(9.0)), None);
    }
}
