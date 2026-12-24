//! Exports one after the other: several projects, several parts, several
//! sizes. Each is a copy of its project from when it was added, so editing
//! can go on.

use super::*;

/// One that is still to be made.
#[derive(Clone)]
pub(super) struct Order {
    pub(super) project: Project,
    pub(super) out: PathBuf,
    pub(super) kind: ExportKind,
    pub(super) range: Option<(f64, f64)>,
    pub(super) scale: f32,
    pub(super) loud: Option<f32>,
    pub(super) engines: export::Engines,
}

/// One that is finished, or isn't going to be.
pub(super) struct Done {
    pub(super) out: PathBuf,
    pub(super) result: Result<PathBuf, String>,
}

/// The parts between the markers, with a name for each. The bits of nothing
/// before the first and after the last aren't parts.
pub(super) fn parts(p: &Project) -> Vec<((f64, f64), String)> {
    let end = p.duration();
    let mut m: Vec<(f64, &str)> = p.markers.iter().filter(|m| m.time < end - 0.1).map(|m| (m.time, m.name.trim())).collect();
    m.sort_by(|a, b| a.0.total_cmp(&b.0));
    if m.first().is_none_or(|f| f.0 > 0.1) {
        m.insert(0, (0.0, ""));
    }
    (0..m.len()).map(|i| ((m[i].0, m.get(i + 1).map_or(end, |n| n.0)), m[i].1.to_string())).filter(|(r, _)| r.1 - r.0 >= 0.1).collect()
}

/// A name that every system takes as a file name.
fn plain_name(s: &str) -> String {
    let s: String = s.chars().map(|c| if c.is_control() || "<>:\"/\\|?*".contains(c) { ' ' } else { c }).take(60).collect();
    s.split_whitespace().collect::<Vec<_>>().join(" ").trim_matches('.').to_string()
}

impl App {
    /// Is somebody making this file already?
    fn being_made(&self, out: &Path) -> bool {
        self.queue.iter().any(|o| o.out == out) || (self.exporting_now() && self.export_job.as_ref().is_some_and(|j| j.out == out))
    }

    fn exporting_now(&self) -> bool {
        self.export_job.as_ref().is_some_and(|j| j.result.lock().is_ok_and(|r| r.is_none()))
    }

    /// An export is being made right now, or waits for its turn.
    pub fn exporting(&self) -> bool {
        self.exporting_now() || !self.queue.is_empty()
    }

    /// What the export window asks for: everything into the queue.
    pub fn start_export(&mut self) {
        let Some(d) = self.export_dialog.clone() else { return };
        let loud = if d.normalize && d.kind != 2 { Some(d.lufs) } else { None };
        let own = self.path.as_ref().and_then(|p| p.file_stem()).map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| "export".into());
        // (several of one project, side by side)
        let base = |b: &str| match d.preset {
            Some(export::Preset::Vertical) => format!("{b} vertical"),
            Some(export::Preset::YouTube4K) => format!("{b} 4K"),
            Some(p) if p.limit().is_some() => format!("{b} small"),
            _ => b.to_string(),
        };
        let order = |p: &Project, range: Option<(f64, f64)>| {
            let (kind, scale) = (d.kind(), if d.kind == 2 { d.gif_scale } else { d.scale });
            let o = Order { project: Project::default(), out: PathBuf::new(), kind, range, scale, loud, engines: d.engines };
            match d.preset {
                // (as loud as those places play everything)
                Some(ready) => {
                    let (project, kind, scale) = ready.plan(p, d.framing);
                    Order { project, kind, scale, loud: Some(-14.0), ..o }
                }
                None => Order { project: p.clone(), ..o },
            }
        };
        // what is to be made, and what it is called
        let mut all: Vec<(Order, String)> = vec![];
        if d.by_markers {
            for (i, (r, name)) in parts(&self.project).into_iter().enumerate() {
                all.push((order(&self.project, Some(r)), format!("{} {} {}", base(&own), i + 1, plain_name(&name)).trim().to_string()));
            }
        } else {
            all.push((order(&self.project, if d.only_range { self.range } else { None }), base(&own)));
        }
        for f in &d.others {
            match other_project(f) {
                Ok(p) => all.push((order(&p, None), base(&f.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default()))),
                Err(e) => self.add_error(format!("{} isn't exported: {e}", f.file_name().unwrap_or_default().to_string_lossy())),
            }
        }
        let Some((first, name)) = all.first() else { return };
        let (ext, label) = (first.kind.ext(), first.kind.label());
        if all.len() == 1 {
            let Some(out) = self.dialog("Export").add_filter(label, &[ext]).set_file_name(format!("{name}.{ext}")).save_file() else { return };
            let Some(out) = self.with_ending(out, ext) else { return };
            if self.being_made(&out) {
                self.add_error(format!("{} is being made already. Choose another name.", out.file_name().unwrap_or_default().to_string_lossy()));
                return;
            }
            all[0].0.out = out;
        } else {
            let mut ask = self.dialog("Where to save the videos");
            if let Some(d) = self.path.as_ref().and_then(|p| p.parent()) {
                ask = ask.set_directory(d);
            }
            let Some(dir) = ask.pick_folder() else { return };
            // (nothing that is there is replaced)
            let mut taken: Vec<PathBuf> = vec![];
            for (o, name) in &mut all {
                let f = (1..).map(|n| dir.join(if n == 1 { format!("{name}.{ext}") } else { format!("{name} ({n}).{ext}") })).find(|f| !f.exists() && !taken.contains(f) && !self.being_made(f)).unwrap_or_default();
                taken.push(f.clone());
                o.out = f;
            }
        }
        self.last_export = self.export_dialog.take();
        self.remember_settings();
        self.stop_playback();
        self.enqueue(all.into_iter().map(|a| a.0).collect());
    }

    pub(super) fn enqueue(&mut self, orders: Vec<Order>) {
        if !self.exporting() {
            self.exported.clear();
            self.export_job = None;
        }
        let waits = self.exporting();
        let n = orders.len();
        self.queue.extend(orders);
        if waits {
            self.status = format!("{} added: {} waiting now", if n == 1 { "One export".into() } else { format!("{n} exports") }, self.queue.len());
        }
        self.poll_exports();
    }

    /// When one is finished, the next one's turn comes. (Also while the
    /// window is minimised.)
    pub(super) fn poll_exports(&mut self) {
        if self.exporting_now() || self.queue.is_empty() {
            return;
        }
        if let Some(j) = self.export_job.take()
            && let Some(result) = j.result.lock().ok().and_then(|r| r.clone())
        {
            self.exported.push(Done { out: j.out.clone(), result });
        }
        let Some(o) = self.queue.pop_front() else { return };
        self.export_began = Some(Instant::now());
        self.export_job = Some(export::start_export(o.project, o.out, o.kind, o.range, o.scale, o.loud, o.engines));
    }

    /// Stop them all.
    pub(super) fn cancel_exports(&mut self) {
        self.queue.clear();
        if let Some(j) = &self.export_job {
            j.cancel.store(true, std::sync::atomic::Ordering::Relaxed);
        }
    }

    pub(super) fn forget_exports(&mut self) {
        self.export_job = None;
        self.exported.clear();
    }

    /// Who may make the H.264, and what there is here.
    pub(super) fn engine_ui(&mut self, ui: &mut egui::Ui) {
        use export::Engines;
        if self.card.is_none() && self.card_rx.is_none() {
            let (tx, rx) = channel();
            let ctx = ui.ctx().clone();
            let size = (self.project.width & !1, self.project.height & !1, self.project.fps);
            std::thread::spawn(move || {
                let _ = tx.send(export::hardware(size).map(|e| e.name()));
                ctx.request_repaint();
            });
            self.card_rx = Some(rx);
        }
        if let Some(r) = self.card_rx.as_ref().and_then(|rx| rx.try_recv().ok()) {
            (self.card, self.card_rx) = (Some(r), None);
        }
        let Some(d) = &mut self.export_dialog else { return };
        ui.horizontal(|ui| {
            ui.label("Encoder");
            ui.selectable_value(&mut d.engines, Engines::Auto, "Auto").on_hover_text("The graphics card if it can, otherwise the processor");
            ui.selectable_value(&mut d.engines, Engines::Hardware, "Hardware").on_hover_text("The encoder in the graphics card: quick, and the processor is free for the rest. Files get a little larger for the same picture. If it fails, the processor makes the video after all.");
            ui.selectable_value(&mut d.engines, Engines::Software, "Software").on_hover_text("The processor (x264): the smallest files for the same picture, and the same on every computer");
        });
        let found = match (d.engines, self.card) {
            (Engines::Software, _) => "The processor makes it (x264).".to_string(),
            (_, None) => "Looking what the graphics card can do…".into(),
            (_, Some(Some(name))) => format!("The graphics card makes it ({name})."),
            (_, Some(None)) => "No graphics card here that can do it: the processor makes it (x264).".into(),
        };
        ui.label(RichText::new(found).weak());
    }

    /// What is to be made: a part, every part, other projects as well.
    pub(super) fn what_ui(&mut self, ui: &mut egui::Ui) {
        let (range, dur, n) = (self.range, self.project.duration(), parts(&self.project).len());
        let pick = self.plain_dialog("Other projects to export");
        let own = self.path.clone();
        let Some(d) = &mut self.export_dialog else { return };
        if ui.add_enabled(range.is_some(), egui::Checkbox::new(&mut d.only_range, match range {
            Some((a, b)) => format!("Only the selected range ({:.1} s of {dur:.1} s)", b - a),
            None => "Only the selected range".into(),
        })).clicked() && d.only_range {
            d.by_markers = false;
        }
        if n < 2 {
            d.by_markers = false;
        }
        if ui.add_enabled(n > 1, egui::Checkbox::new(&mut d.by_markers, if n > 1 { format!("A file of its own for each part between the markers ({n})") } else { "A file of its own for each part between the markers".into() }))
            .on_disabled_hover_text(crate::system::keys("Put markers on the timeline first, with M"))
            .clicked()
            && d.by_markers
        {
            d.only_range = false;
        }
        ui.horizontal(|ui| {
            if ui.button("Other projects too…").on_hover_text("Choose projects to export after this one, with the same settings").clicked()
                && let Some(f) = pick.add_filter("CamTux project", &[PROJECT_EXT]).pick_files()
            {
                for f in f {
                    if !d.others.contains(&f) && own.as_ref() != Some(&f) {
                        d.others.push(f);
                    }
                }
            }
            if !d.others.is_empty() {
                let names: Vec<String> = d.others.iter().map(|f| f.file_stem().unwrap_or_default().to_string_lossy().to_string()).collect();
                ui.label(format!("and {} other{}", names.len(), if names.len() == 1 { "" } else { "s" })).on_hover_text(names.join("\n"));
                if ui.small_button("✕").on_hover_text("Only this one").clicked() {
                    d.others.clear();
                }
            }
        });
    }

    /// How it goes, and what is still to come.
    pub(super) fn exports_window(&mut self, ctx: &egui::Context) {
        let Some(job) = self.export_job.clone().filter(|_| !self.quit_export) else { return };
        let done = job.result.lock().map(|r| r.clone()).unwrap_or_default();
        let several = !self.exported.is_empty() || !self.queue.is_empty();
        let all = self.exported.len() + self.queue.len() + 1;
        let title = match &done {
            None if several => format!("Exporting {} of {all}", self.exported.len() + 1),
            None => "Exporting".into(),
            Some(_) if several => "Exports finished".into(),
            Some(Ok(_)) => "Export finished".into(),
            Some(Err(e)) if e == export::CANCELLED => e.clone(),
            Some(Err(_)) => "Export failed".into(),
        };
        let short = |p: &Path| p.file_name().unwrap_or_default().to_string_lossy().to_string();
        // (it can be moved out of the way: editing goes on meanwhile)
        egui::Window::new(title).id(egui::Id::unique("exporting")).collapsible(done.is_none()).resizable(false).pivot(egui::Align2::CENTER_CENTER).default_pos(ctx.content_rect().center()).show(ctx, |ui| {
            ui.set_min_width(360.0);
            // those before it
            let made = |ui: &mut egui::Ui, out: &Path, r: &Result<PathBuf, String>| {
                ui.horizontal(|ui| match r {
                    Ok(p) => {
                        ui.label(RichText::new("✔").color(ACCENT));
                        ui.add(egui::Label::new(short(p)).truncate()).on_hover_text(p.display().to_string());
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.small_button("Play").clicked() {
                                crate::proc::open(p);
                            }
                        });
                    }
                    Err(e) if e == export::CANCELLED => {
                        ui.label(RichText::new(format!("–  {} (cancelled)", short(out))).weak());
                    }
                    Err(e) => {
                        ui.label(RichText::new(format!("⚠  {}: {}", short(out), e.lines().next().unwrap_or(""))).color(REC_RED)).on_hover_text(e);
                    }
                });
            };
            egui::ScrollArea::vertical().id_salt("made").max_height(160.0).show(ui, |ui| {
                for d in &self.exported {
                    made(ui, &d.out, &d.result);
                }
                if several && let Some(r) = &done {
                    made(ui, &job.out, r);
                }
            });
            if several && done.is_none() && !self.exported.is_empty() {
                ui.separator();
            }
            match &done {
                None => {
                    ui.label(if several { short(&job.out) } else { job.out.display().to_string() }).on_hover_text(job.out.display().to_string());
                    ui.add(egui::ProgressBar::new(job.fraction()).show_percentage().desired_width(360.0));
                    let stage = job.stage.lock().map(|s| *s).unwrap_or("");
                    // how long still, once that can be told
                    let left = self.export_began.map(|b| b.elapsed().as_secs_f64()).filter(|s| *s > 4.0 && job.fraction() > 0.03).map(|s| s * (1.0 / job.fraction() as f64 - 1.0));
                    let left = left.map(|l| if l < 60.0 { format!("about {} seconds left", (l / 5.0).ceil().max(1.0) * 5.0) } else { format!("about {} minutes left", (l / 60.0).ceil()) });
                    let text = if stage.is_empty() { left.unwrap_or_else(|| " ".into()) } else { stage.to_string() };
                    ui.label(RichText::new(text).weak().small());
                    if !self.queue.is_empty() {
                        ui.separator();
                        ui.label(RichText::new("After that").weak().small());
                        let mut drop = None;
                        egui::ScrollArea::vertical().id_salt("waiting").max_height(130.0).show(ui, |ui| {
                            for (i, o) in self.queue.iter().enumerate() {
                                ui.horizontal(|ui| {
                                    if ui.small_button("✕").on_hover_text("Don't make this one").clicked() {
                                        drop = Some(i);
                                    }
                                    ui.add(egui::Label::new(short(&o.out)).truncate()).on_hover_text(o.out.display().to_string());
                                });
                            }
                        });
                        if let Some(i) = drop {
                            self.queue.remove(i);
                        }
                    }
                    ui.horizontal(|ui| {
                        if ui.button(if self.queue.is_empty() { "Cancel" } else { "Cancel this one" }).clicked() {
                            job.cancel.store(true, std::sync::atomic::Ordering::Relaxed);
                        }
                        if !self.queue.is_empty() && ui.button("Cancel all").clicked() {
                            self.cancel_exports();
                        }
                    });
                }
                Some(Ok(p)) => {
                    if !several {
                        ui.label(job.out.display().to_string());
                        ui.label(RichText::new("Export finished ✔").color(ACCENT));
                        let by = job.made_by.lock().map(|m| *m).unwrap_or("");
                        if !by.is_empty() {
                            ui.label(RichText::new(format!("Made in {} with {by}", took(job.took()))).weak().small());
                        }
                        if *p != job.out {
                            ui.label(RichText::new(format!("The old file is open in another program and couldn't be replaced, so this one is called {}.", short(p))).weak());
                        }
                    }
                    ui.horizontal(|ui| {
                        if ui.button(if cfg!(target_os = "macos") { "Show in Finder" } else { "Show in folder" }).clicked() {
                            crate::proc::show(p);
                        }
                        if !several && ui.button("Play").clicked() {
                            crate::proc::open(p);
                        }
                        if ui.button("Close").clicked() {
                            self.forget_exports();
                        }
                    });
                }
                Some(Err(e)) => {
                    if !several {
                        ui.label(job.out.display().to_string());
                        if e == export::CANCELLED {
                            ui.label("Nothing was changed on the disk.");
                        } else {
                            ui.label(RichText::new(e).color(REC_RED));
                        }
                    }
                    if ui.button("Close").clicked() {
                        self.forget_exports();
                    }
                }
            }
        });
        if done.is_none() {
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
        }
    }
}

fn took(s: f64) -> String {
    if s < 90.0 { format!("{} seconds", s.round().max(1.0)) } else { format!("{} minutes", (s / 60.0).round()) }
}

/// A project that isn't open, whole enough to be exported.
fn other_project(f: &Path) -> Result<Project, String> {
    if crate::pack::is_packed(f) {
        return Err("it is packed together with its media. Open it first, and save it as a project.".into());
    }
    let (mut p, _) = Project::load_with_notes(f).map_err(|e| e.to_string())?;
    files::find_moved(&mut p, f);
    if p.duration() <= 0.0 {
        return Err("there is nothing on its timeline.".into());
    }
    let gone: Vec<String> = p.media.iter().filter(|m| !media::is_safe_media_path(&m.path) && p.tracks.iter().flat_map(|t| &t.clips).any(|c| c.media_id() == Some(m.id))).map(|m| m.path.display().to_string()).collect();
    if !gone.is_empty() {
        return Err(format!("these files can't be found:\n{}", gone.join("\n")));
    }
    Ok(p)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parts_go_from_marker_to_marker() {
        let mut p = Project::default();
        let c = p.make_clip(ClipContent::Text(TextAnn::default()), 0.0, 10.0);
        p.tracks[0].clips.push(c);
        assert_eq!(parts(&p).len(), 1);
        p.markers = vec![Marker { id: 1, time: 6.0, name: "End: \"what now?\"".into() }, Marker { id: 2, time: 2.5, name: "Middle".into() }, Marker { id: 3, time: 10.0, name: "after".into() }];
        assert_eq!(parts(&p), [((0.0, 2.5), String::new()), ((2.5, 6.0), "Middle".into()), ((6.0, 10.0), "End: \"what now?\"".into())]);
        p.markers.push(Marker { id: 4, time: 0.0, name: "Start".into() });
        assert_eq!(parts(&p)[0], ((0.0, 2.5), "Start".into()));
        assert_eq!(parts(&p).len(), 3);
        assert_eq!(plain_name("End: \"what now?\" ../x"), "End what now .. x");
    }
}
