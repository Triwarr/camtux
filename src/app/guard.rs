//! Not losing work to somebody else's: a project file that was changed on
//! the disk since it was opened, and one that is open in two windows.

use super::*;

/// What a file was like when it was read or written last.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Stamp {
    when: Option<std::time::SystemTime>,
    len: u64,
    sum: String,
}

impl Stamp {
    pub(super) fn of(f: &Path) -> Option<Stamp> {
        let m = std::fs::metadata(f).ok()?;
        Some(Stamp { when: m.modified().ok(), len: m.len(), sum: crate::proc::sha256_file(f)? })
    }
    /// Is it still the same? (One that was only touched is.)
    fn still(&self, f: &Path) -> bool {
        let Ok(m) = std::fs::metadata(f) else { return true }; // gone: nothing to lose
        if m.len() == self.len && m.modified().ok() == self.when && self.when.is_some_and(|w| w.elapsed().is_ok_and(|e| e.as_secs() > 2)) {
            return true;
        }
        crate::proc::sha256_file(f).is_none_or(|s| s == self.sum)
    }
}

/// The sign that a project is open in this window. It is in CamTux's own
/// folder, not beside the project, and goes by itself when CamTux does.
pub(super) struct Mine {
    file: PathBuf,
    _lock: std::fs::File,
}

fn sign_of(project: &Path) -> Option<PathBuf> {
    let p = std::fs::canonicalize(project).unwrap_or_else(|_| project.to_path_buf());
    let d = App::autosave_dir().parent()?.join("open");
    std::fs::create_dir_all(&d).ok()?;
    Some(d.join(format!("{:016x}.lock", media::hash_str(&p.to_string_lossy()))))
}

impl Mine {
    /// None: another window has it. (Where it can't be told, it's free.)
    fn take(project: &Path) -> Result<Option<Mine>, ()> {
        let Some(file) = sign_of(project) else { return Ok(None) };
        let Ok(f) = std::fs::OpenOptions::new().create(true).truncate(false).write(true).open(&file) else { return Ok(None) };
        // (a helper program that is just being started holds everything this
        // program has open for a moment: look again before saying so)
        for _ in 0..12 {
            match f.try_lock() {
                Ok(()) => return Ok(Some(Mine { file, _lock: f })),
                Err(std::fs::TryLockError::WouldBlock) => std::thread::sleep(std::time::Duration::from_millis(20)),
                Err(_) => return Ok(None),
            }
        }
        Err(())
    }
}

/// A question about the project's file.
pub(super) enum Clash {
    /// It was changed on the disk; the user wanted to save over it.
    Changed(PathBuf),
    /// It is open in another window; the user wants to open it here too.
    Open(PathBuf),
}

impl App {
    /// This window has this project now (or none).
    pub(super) fn now_mine(&mut self, project: Option<&Path>) {
        let same = project.and_then(sign_of);
        if self.mine.as_ref().map(|m| &m.file) != same.as_ref() || same.is_none() {
            self.mine = None;
            self.mine = project.and_then(|p| Mine::take(p).ok().flatten());
        }
        self.disk = project.and_then(Stamp::of);
    }

    /// Is this project open in another window?
    pub(super) fn open_elsewhere(&self, project: &Path) -> bool {
        // (this window's own sign isn't another's)
        if self.mine.as_ref().is_some_and(|m| Some(&m.file) == sign_of(project).as_ref()) {
            return false;
        }
        Mine::take(project).is_err()
    }

    /// May it be saved there? If not, the question is on the screen.
    pub(super) fn may_save(&mut self, to: &Path) -> bool {
        let own = self.path.as_deref() == Some(to);
        if own && self.disk.as_ref().is_some_and(|d| !d.still(to)) {
            self.clash = Some(Clash::Changed(to.to_path_buf()));
            return false;
        }
        true
    }

    pub(super) fn clash_window(&mut self, ctx: &egui::Context) {
        let Some(c) = &self.clash else { return };
        #[derive(PartialEq)]
        enum Do {
            Over,
            SaveAs,
            Reload,
            Anyway,
            No,
        }
        let mut act = None;
        let name = |p: &Path| p.file_name().unwrap_or_default().to_string_lossy().to_string();
        let title = if matches!(c, Clash::Open(_)) { "Already open" } else { "The file was changed" };
        egui::Window::new(title).collapsible(false).resizable(false).anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0]).show(ctx, |ui| {
            ui.set_width(460.0);
            match c {
                Clash::Changed(p) => {
                    ui.label(format!("{} was changed on the disk since you opened it here: in another CamTux window, by another person, or by a program that keeps folders the same.", name(p)));
                    ui.add_space(4.0);
                    ui.label(RichText::new("If you overwrite it, those changes are gone. Save as keeps both.").color(theme::MUTED));
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        if ui.add(theme::primary("Save as…")).clicked() {
                            act = Some(Do::SaveAs);
                        }
                        if ui.button("Overwrite").clicked() {
                            act = Some(Do::Over);
                        }
                        if ui.button("Reload").on_hover_text("Open it as it is on the disk now. What you changed here is dropped.").clicked() {
                            act = Some(Do::Reload);
                        }
                        if ui.button("Cancel").clicked() {
                            act = Some(Do::No);
                        }
                    });
                }
                Clash::Open(p) => {
                    ui.label(format!("{} is open in another CamTux window.", name(p)));
                    ui.add_space(4.0);
                    ui.label(RichText::new("Working on it in two places is asking for trouble: the last one to save wins. CamTux warns you before that happens.").color(theme::MUTED));
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        if ui.add(theme::primary("Don't open it here")).clicked() {
                            act = Some(Do::No);
                        }
                        if ui.button("Open it anyway").clicked() {
                            act = Some(Do::Anyway);
                        }
                    });
                }
            }
        });
        let Some(act) = act else { return };
        let Some(Clash::Changed(p) | Clash::Open(p)) = self.clash.take() else { return };
        match act {
            Do::Over => {
                self.disk = None;
                self.save(false);
            }
            Do::SaveAs => {
                self.save(true);
            }
            Do::Reload | Do::Anyway => self.open_now(&p),
            Do::No => {}
        }
    }
}
