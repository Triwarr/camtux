//! A project with all its media in one file.
//!
//! A normal `.camtux` file only holds the instructions: which files are on
//! the timeline, where they are cut, what is drawn over them. "Save a copy
//! with all media" makes a `.camtux` that also has the videos, sounds and
//! pictures inside, to keep as a backup or to take to another computer. It is
//! a zip file, so any zip program can look into it; CamTux tells the two kinds
//! apart by their first bytes. Opening one unpacks it into a folder of its
//! own, and the project there is an ordinary one again.

use crate::app::{ACCENT, App};
use crate::media;
use crate::model::{PROJECT_EXT, Project};
use eframe::egui::{self, RichText};
use std::collections::HashMap;
use std::fs::File;
use std::io::{BufReader, BufWriter, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use zip::write::SimpleFileOptions;

/// The project inside such a file.
const INSIDE: &str = "project.camtux";
/// Written next to an unpacked project: which file it came from.
const NOTE: &str = ".camtux-unpacked";

/// Is this a project with its media inside (or another zip file)?
pub fn is_packed(p: &Path) -> bool {
    let mut b = [0u8; 4];
    File::open(p).and_then(|mut f| f.read_exact(&mut b)).is_ok() && &b == b"PK\x03\x04"
}

/// What a finished job leaves.
#[derive(Clone, Debug)]
pub enum Done {
    /// The file, and what couldn't go into it.
    Packed(PathBuf, Vec<String>),
    /// The project file in its new folder.
    Unpacked(PathBuf),
}

/// Packing or unpacking, on its own thread.
#[derive(Default)]
pub struct Job {
    done: AtomicU64,
    total: AtomicU64,
    cancel: AtomicBool,
    result: Mutex<Option<Result<Done, String>>>,
}

const CANCELLED: &str = "cancelled";

impl Job {
    fn start(work: impl FnOnce(&Job) -> anyhow::Result<Done> + Send + 'static) -> Arc<Job> {
        let job = Arc::new(Job::default());
        let j = job.clone();
        std::thread::spawn(move || {
            let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| work(&j))).unwrap_or_else(|_| Err(anyhow::anyhow!("internal error")));
            *j.result.lock().unwrap_or_else(|e| e.into_inner()) = Some(r.map_err(|e| format!("{e:#}")));
        });
        job
    }
    fn take(&self) -> Option<Result<Done, String>> {
        self.result.lock().unwrap_or_else(|e| e.into_inner()).take()
    }
    fn share(&self) -> f32 {
        let t = self.total.load(Ordering::Relaxed);
        if t == 0 { 0.0 } else { (self.done.load(Ordering::Relaxed) as f64 / t as f64).min(1.0) as f32 }
    }
    /// Copy up to `most` bytes, counting them.
    fn copy(&self, from: &mut impl Read, to: &mut impl Write, most: u64) -> anyhow::Result<u64> {
        let mut buf = vec![0u8; 256 << 10];
        let mut n = 0;
        while n < most {
            anyhow::ensure!(!self.cancel.load(Ordering::Relaxed), CANCELLED);
            let want = buf.len().min((most - n) as usize);
            let k = from.read(&mut buf[..want])?;
            if k == 0 {
                break;
            }
            to.write_all(&buf[..k])?;
            n += k as u64;
            self.done.fetch_add(k as u64, Ordering::Relaxed);
        }
        Ok(n)
    }
}

/// A file or folder name every system can have.
fn plain(name: &str) -> String {
    let s: String = name.chars().map(|c| if c.is_control() || "<>:\"/\\|?*".contains(c) { '_' } else { c }).collect();
    let s = s.trim().trim_end_matches('.').to_string();
    let stem = s.split('.').next().unwrap_or("").to_ascii_uppercase();
    let taken = ["CON", "PRN", "AUX", "NUL"].contains(&stem.as_str()) || (stem.len() == 4 && (stem.starts_with("COM") || stem.starts_with("LPT")) && stem.ends_with(|c: char| c.is_ascii_digit()));
    if s.is_empty() || taken { format!("_{s}") } else { s }
}

/// Gives every file its place in the zip: "media/<its folder>/<its name>".
#[derive(Default)]
struct Places {
    folders: HashMap<PathBuf, String>,
    files: HashMap<PathBuf, String>,
}

impl Places {
    fn unique(want: String, taken: impl Fn(&str) -> bool) -> String {
        if !taken(&want) {
            return want;
        }
        let (stem, ext) = match want.rsplit_once('.') {
            Some((s, e)) if !s.is_empty() => (s.to_string(), format!(".{e}")),
            _ => (want.clone(), String::new()),
        };
        (2..).map(|n| format!("{stem} {n}{ext}")).find(|s| !taken(s)).unwrap_or(want)
    }
    fn of(&mut self, file: &Path) -> String {
        if let Some(p) = self.files.get(file) {
            return p.clone();
        }
        let dir = file.parent().unwrap_or(Path::new("")).to_path_buf();
        // (a recording's folder keeps its name: it says when it was made)
        let folder = match self.folders.get(&dir) {
            Some(f) => f.clone(),
            None => {
                let name = plain(&dir.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| "files".into()));
                let f = Self::unique(name, |n| self.folders.values().any(|v| v.eq_ignore_ascii_case(n)));
                self.folders.insert(dir, f.clone());
                f
            }
        };
        let name = plain(&file.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default());
        let at = |n: &str| format!("media/{folder}/{n}");
        let name = Self::unique(name, |n| self.files.values().any(|v| v.eq_ignore_ascii_case(&at(n))));
        self.files.insert(file.to_path_buf(), at(&name));
        at(&name)
    }
}

/// Save `p` with everything it uses in one file.
fn pack(mut p: Project, out: &Path, job: &Job) -> anyhow::Result<Done> {
    let mut places = Places::default();
    let mut files: Vec<(PathBuf, String)> = vec![];
    let mut gone = vec![];
    let mut add = |f: &Path, needed: bool| -> Option<PathBuf> {
        if !f.is_file() {
            if needed && !gone.contains(&f.display().to_string()) {
                gone.push(f.display().to_string());
            }
            return None;
        }
        let at = places.of(f);
        if !files.iter().any(|(_, a)| *a == at) {
            files.push((f.to_path_buf(), at.clone()));
        }
        Some(at.into())
    };
    for m in &mut p.media {
        if let Some(l) = &m.cursor_log {
            m.cursor_log = add(l, false);
        }
        // (one that is missing keeps its old path, as in any project)
        if let Some(at) = add(&m.path, true) {
            m.path = at;
        }
    }
    for c in p.tracks.iter_mut().flat_map(|t| &mut t.clips) {
        if let Some(l) = &c.look.lut
            && let Some(at) = add(l, true)
        {
            c.look.lut = Some(at);
        }
    }
    let size = |f: &Path| std::fs::metadata(f).map(|m| m.len()).unwrap_or(0);
    job.total.store(files.iter().map(|f| size(&f.0)).sum(), Ordering::Relaxed);
    let name = out.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    let tmp = crate::export::TempFile(out.with_file_name(format!(".{name}.part-{}", std::process::id())));
    let mut z = zip::ZipWriter::new(BufWriter::with_capacity(1 << 20, File::create(&tmp.0)?));
    let small = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    z.start_file(INSIDE, small)?;
    z.write_all(serde_json::to_string_pretty(&p)?.as_bytes())?;
    for (from, at) in &files {
        // (videos and most sounds can't be made any smaller)
        let shrinks = from.extension().is_some_and(|e| ["wav", "bmp", "aiff", "aif", "json", "cube"].iter().any(|x| e.eq_ignore_ascii_case(x)));
        let method = if shrinks { zip::CompressionMethod::Deflated } else { zip::CompressionMethod::Stored };
        let o = SimpleFileOptions::default().compression_method(method).compression_level(shrinks.then_some(1)).large_file(size(from) > 0xF000_0000);
        z.start_file(at.as_str(), o)?;
        let mut f = BufReader::new(File::open(from).map_err(|e| anyhow::anyhow!("{}: {e}", from.display()))?);
        job.copy(&mut f, &mut z, u64::MAX)?;
    }
    let mut w = z.finish()?;
    w.flush()?;
    w.get_ref().sync_all()?;
    drop(w);
    crate::proc::rename(&tmp.0, out)?;
    Ok(Done::Packed(out.to_path_buf(), gone))
}

/// May this be taken out of a zip file? Only what a project uses.
fn wanted(p: &Path) -> bool {
    let ext = p.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    media::MEDIA_EXTS.contains(&ext.as_str()) || ["cube", "srt", "vtt", PROJECT_EXT].contains(&ext.as_str()) || p.file_name().is_some_and(|n| n == "cursor.json")
}

/// What is in such a file: enough to ask what to do with it.
#[derive(Clone, Debug)]
pub struct Contents {
    /// Bytes once unpacked.
    pub bytes: u64,
    /// Tells this file from every other one.
    mark: String,
    /// The project in it.
    project: String,
}

fn look_into(file: &Path) -> anyhow::Result<Contents> {
    let mut z = zip::ZipArchive::new(BufReader::new(File::open(file)?)).map_err(|e| anyhow::anyhow!("The file is damaged ({e})."))?;
    let (mut bytes, mut mark, mut projects) = (0u64, String::new(), vec![]);
    for i in 0..z.len() {
        let e = z.by_index_raw(i)?;
        let Some(name) = e.enclosed_name().filter(|n| wanted(n)) else { continue };
        let full = e.name()?.to_string();
        bytes = bytes.saturating_add(e.size());
        mark.push_str(&format!("{full}|{}|{:x};", e.size(), e.crc32()));
        if name.extension().is_some_and(|x| x.eq_ignore_ascii_case(PROJECT_EXT)) {
            projects.push(full);
        }
    }
    projects.sort_by_key(|p| (p != INSIDE, p.matches('/').count(), p.clone()));
    let project = projects.into_iter().next().ok_or_else(|| anyhow::anyhow!("There is no CamTux project in it."))?;
    Ok(Contents { bytes, mark: format!("{:x}", media::hash_str(&mark)), project })
}

/// Take everything out into a new folder in `into`.
fn unpack(file: &Path, what: &Contents, into: &Path, job: &Job) -> anyhow::Result<Done> {
    job.total.store(what.bytes, Ordering::Relaxed);
    let stem = plain(&file.file_stem().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| "project".into()));
    std::fs::create_dir_all(into)?;
    let dir = into.join(Places::unique(stem.clone(), |n| into.join(n).exists()));
    // (under another name until it is complete)
    let part = into.join(format!(".{stem}.part-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&part);
    let r = (|| -> anyhow::Result<PathBuf> {
        let mut z = zip::ZipArchive::new(BufReader::new(File::open(file)?))?;
        for i in 0..z.len() {
            let mut e = z.by_index(i)?;
            if e.is_dir() || e.is_symlink() {
                continue;
            }
            let Some(name) = e.enclosed_name().filter(|n| wanted(n)) else { continue };
            let to = part.join(name);
            if let Some(d) = to.parent() {
                std::fs::create_dir_all(d)?;
            }
            let (size, mut w) = (e.size(), BufWriter::with_capacity(1 << 20, File::create(&to)?));
            let n = job.copy(&mut e, &mut w, size)?;
            anyhow::ensure!(n == size, "{} is cut off", to.file_name().unwrap_or_default().to_string_lossy());
            w.flush()?;
        }
        let project = zip_path(&part, &what.project);
        if is_packed(&project) {
            // (a zip file around one of these)
            return Ok(project.strip_prefix(&part)?.to_path_buf());
        }
        let home = project.parent().unwrap_or(&part).to_path_buf();
        // where everything is now (first of all: a project is checked when it
        // is read, and what isn't there is left out)…
        let mut v: serde_json::Value = serde_json::from_slice(&std::fs::read(&project)?).map_err(|e| anyhow::anyhow!("The project in it is damaged ({e})."))?;
        let place = |old: &mut serde_json::Value| {
            if let Some(f) = old.as_str().and_then(|o| crate::app::near(&home, Path::new(o))) {
                *old = f.to_string_lossy().into();
            }
        };
        for m in v["media"].as_array_mut().into_iter().flatten() {
            place(&mut m["path"]);
            place(&mut m["cursor_log"]);
        }
        for c in v["tracks"].as_array_mut().into_iter().flatten().filter_map(|t| t["clips"].as_array_mut()).flatten() {
            if let Some(l) = c["look"].get_mut("lut") {
                place(l);
            }
        }
        let mut p = Project::parse(&v.to_string())?.0;
        // …and where it will be, once the folder has its own name
        let own = |f: &mut PathBuf| {
            if let Ok(rest) = f.strip_prefix(&part) {
                *f = dir.join(rest);
            }
        };
        for m in &mut p.media {
            own(&mut m.path);
            m.cursor_log.as_mut().map(own);
        }
        for c in p.tracks.iter_mut().flat_map(|t| &mut t.clips) {
            c.look.lut.as_mut().map(own);
        }
        let named = home.join(format!("{stem}.{PROJECT_EXT}"));
        if named != project {
            std::fs::remove_file(&project)?;
        }
        p.save(&named)?;
        Ok(named.strip_prefix(&part)?.to_path_buf())
    })();
    let r = r.and_then(|project| {
        std::fs::write(part.join(NOTE), format!("{}\n{}", what.mark, project.display()))?;
        crate::proc::rename(&part, &dir)?;
        Ok(Done::Unpacked(dir.join(project)))
    });
    if r.is_err() {
        let _ = std::fs::remove_dir_all(&part);
    }
    r
}

fn zip_path(root: &Path, name: &str) -> PathBuf {
    name.split(['/', '\\']).filter(|p| !p.is_empty() && *p != "." && *p != "..").fold(root.to_path_buf(), |d, p| d.join(p))
}

/// The project this very file was unpacked to before, in `into`.
fn unpacked_before(what: &Contents, into: &Path) -> Option<PathBuf> {
    std::fs::read_dir(into).ok()?.flatten().find_map(|d| {
        let note = std::fs::read_to_string(d.path().join(NOTE)).ok()?;
        let (mark, project) = note.split_once('\n')?;
        let p = d.path().join(project);
        (mark == what.mark && p.is_file()).then_some(p)
    })
}

/// A file with its media inside is to be opened: where should they go?
pub struct Ask {
    file: PathBuf,
    what: Contents,
    into: PathBuf,
    before: Option<PathBuf>,
}

pub fn megabytes(b: u64) -> String {
    match b {
        0..1_000_000 => "less than 1 MB".into(),
        1_000_000..1_000_000_000 => format!("{} MB", b / 1_000_000),
        _ => format!("{:.1} GB", b as f64 / 1e9),
    }
}

impl App {
    /// File › Save a copy with all media.
    pub fn pack_dialog(&mut self) {
        if self.recording_busy() {
            self.status = "Stop the recording first.".into();
            return;
        }
        if self.pack_job.is_some() {
            return;
        }
        if self.project.media.is_empty() && self.project.duration() <= 0.0 {
            self.status = "There is nothing in this project yet".into();
            return;
        }
        let stem = self.path.as_ref().and_then(|p| p.file_stem()).map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| "untitled".into());
        let d = self.dialog().set_title("Save a copy with all media").add_filter("CamTux project with media", &[PROJECT_EXT]).set_file_name(format!("{stem} with media.{PROJECT_EXT}"));
        let Some(out) = d.save_file().and_then(|p| self.with_ending(p, PROJECT_EXT)) else { return };
        self.pack_to(out);
    }

    fn pack_to(&mut self, out: PathBuf) {
        let same = |a: &Path| std::fs::canonicalize(a).ok().zip(std::fs::canonicalize(&out).ok()).is_some_and(|(a, b)| a == b);
        // (the project itself keeps being the small file it is)
        if self.path.as_deref().is_some_and(same) {
            self.error = Some("That is the project you are working on. Give the copy another name.".into());
            return;
        }
        self.stop_playback();
        let p = self.project.clone();
        self.pack_job = Some((true, Job::start(move |j| pack(p, &out, j))));
    }

    /// Ask where a project with its media inside should go.
    pub fn open_packed(&mut self, file: &Path) {
        match look_into(file) {
            Ok(what) => {
                let into = self.rec_settings.out_root.join("projects");
                let before = unpacked_before(&what, &into);
                self.unpack_ask = Some(Ask { file: file.to_path_buf(), what, into, before });
            }
            Err(e) => self.error = Some(format!("Could not open {}:\n{e:#}", file.display())),
        }
    }

    pub fn stop_packing(&mut self) {
        if let Some((_, j)) = &self.pack_job {
            j.cancel.store(true, Ordering::Relaxed);
        }
    }

    /// CamTux closes: don't leave half a file.
    pub fn end_packing(&mut self) {
        self.stop_packing();
        if let Some((_, j)) = self.pack_job.take() {
            let from = std::time::Instant::now();
            while j.take().is_none() && from.elapsed().as_secs() < 5 {
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
        }
    }

    pub fn pack_windows(&mut self, ctx: &egui::Context) {
        if let Some(a) = &mut self.unpack_ask {
            let (mut go, mut cancel, mut before) = (false, false, false);
            let mut elsewhere = false;
            egui::Window::new("Open a project with its media").collapsible(false).resizable(false).anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0]).show(ctx, |ui| {
                ui.set_width(440.0);
                let name = a.file.file_name().unwrap_or_default().to_string_lossy().to_string();
                ui.label(format!("{name} has its videos, sounds and pictures inside ({}).", megabytes(a.what.bytes)));
                ui.add_space(4.0);
                if a.before.is_some() {
                    ui.label("You have opened it before. Go on with that project, with the changes you saved in it, or unpack the file again as a new one?");
                } else {
                    ui.label("CamTux puts them in a folder of their own, and opens the project there:");
                }
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    ui.label(RichText::new(a.into.display().to_string()).color(crate::theme::MUTED));
                    elsewhere = ui.small_button("Change…").clicked();
                });
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if a.before.is_some() {
                        before = ui.add(crate::theme::primary("Go on with it")).clicked();
                        go = ui.button("Unpack again").clicked();
                    } else {
                        go = ui.add(crate::theme::primary("Unpack and open")).clicked();
                    }
                    cancel = ui.button("Cancel").clicked();
                });
            });
            if elsewhere {
                let d = self.dialog().set_title("Where to unpack it").pick_folder();
                if let (Some(d), Some(a)) = (d, &mut self.unpack_ask) {
                    a.before = unpacked_before(&a.what, &d);
                    a.into = d;
                }
            } else if (go || before || cancel)
                && let Some(a) = self.unpack_ask.take()
            {
                match a.before.filter(|_| before) {
                    Some(p) => self.open_path(&p),
                    None if go => self.pack_job = Some((false, Job::start(move |j| unpack(&a.file, &a.what, &a.into, j)))),
                    None => {}
                }
            }
        }
        let Some((packing, job)) = self.pack_job.clone() else { return };
        ctx.request_repaint_after(std::time::Duration::from_millis(100));
        if let Some(r) = job.take() {
            self.pack_job = None;
            match r {
                Ok(Done::Packed(f, gone)) => {
                    let size = std::fs::metadata(&f).map(|m| m.len()).unwrap_or(0);
                    self.status = format!("Saved a copy with all media: {} ({})", f.display(), megabytes(size));
                    if !gone.is_empty() {
                        self.add_error(format!("The copy was saved, but without these files, which can't be found:\n\n{}", gone.join("\n")));
                    }
                }
                Ok(Done::Unpacked(p)) => self.open_path(&p),
                Err(e) if e == CANCELLED => self.status = "Cancelled".into(),
                Err(e) => self.error = Some(format!("{}:\n{e}", if packing { "The copy could not be saved" } else { "The project could not be unpacked" })),
            }
            return;
        }
        egui::Window::new(if packing { "Saving a copy with all media" } else { "Unpacking the project" }).collapsible(false).resizable(false).anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0]).show(ctx, |ui| {
            ui.set_width(360.0);
            ui.add(egui::ProgressBar::new(job.share()).fill(ACCENT).show_percentage());
            ui.add_space(6.0);
            if ui.button("Cancel").clicked() {
                self.stop_packing();
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::*;

    #[test]
    fn names_every_system_can_have() {
        assert_eq!(plain("a:b?.mp4"), "a_b_.mp4");
        assert_eq!(plain("con.wav"), "_con.wav");
        assert_eq!(plain("Zomer 2026 ☀.png"), "Zomer 2026 ☀.png");
        assert_eq!((plain("name. "), plain("")), ("name".into(), "_".into()));
    }

    /// Pack a project, take the originals away, unpack it: everything is
    /// there, and it is the same project.
    #[test]
    fn there_and_back() {
        let dir = std::env::temp_dir().join(format!("camtux-pack-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mk = |p: &str, data: &[u8]| {
            let f = dir.join("in").join(p);
            std::fs::create_dir_all(f.parent().unwrap()).unwrap();
            std::fs::write(&f, data).unwrap();
            f
        };
        let big: Vec<u8> = (0..900_000u32).flat_map(|i| i.wrapping_mul(2654435761).to_le_bytes()).collect();
        let screen = mk("recording-2026-12-23_10-11-12/screen.mp4", &big);
        let log = mk("recording-2026-12-23_10-11-12/cursor.json", b"{}");
        let (a, b) = (mk("one/sound.wav", b"first"), mk("two/one/sound.wav", b"second"));
        let lut = mk("look.cube", b"LUT_3D_SIZE 2");
        let mut p = Project::default();
        for (f, l) in [(&screen, Some(log)), (&a, None), (&b, None), (&dir.join("in/gone.mp3"), None)] {
            let id = p.new_id();
            p.media.push(MediaItem { id, path: f.clone(), kind: MediaKind::Audio, duration: 3.0, width: 0, height: 0, has_audio: true, cursor_log: l, cursor_layer: false });
            let mut c = p.make_clip(ClipContent::Media { media_id: id }, id as f64 * 4.0, 3.0);
            c.look.lut = Some(lut.clone());
            p.tracks[0].clips.push(c);
        }
        let out = dir.join("Vakantie.camtux");
        let job = Job::default();
        let Done::Packed(_, gone) = pack(p.clone(), &out, &job).unwrap() else { panic!() };
        assert_eq!(gone, [dir.join("in/gone.mp3").display().to_string()]);
        assert!(is_packed(&out) && (job.share() - 1.0).abs() < 1e-6);
        assert!(!std::fs::read_dir(&dir).unwrap().flatten().any(|e| e.file_name().to_string_lossy().contains(".part")));
        // 7-Zip and the like can read it
        if crate::proc::on_path("unzip") {
            assert!(crate::proc::command("unzip").arg("-tq").arg(&out).stdout(std::process::Stdio::null()).status().unwrap().success());
        }
        std::fs::remove_dir_all(dir.join("in")).unwrap();
        let what = look_into(&out).unwrap();
        assert!(what.bytes > big.len() as u64);
        let into = dir.join("projects");
        assert!(unpacked_before(&what, &into).is_none());
        let Done::Unpacked(f) = unpack(&out, &what, &into, &Job::default()).unwrap() else { panic!() };
        assert_eq!(f, into.join("Vakantie").join("Vakantie.camtux"));
        assert_eq!(unpacked_before(&what, &into), Some(f.clone()));
        let q = Project::load(&f).unwrap();
        assert_eq!(q.media[0].name(), "Screen 12-23 10:11");
        assert_eq!(std::fs::read(&q.media[0].path).unwrap(), big);
        assert!(q.media[0].cursor_log.as_ref().unwrap().is_file());
        assert_eq!((std::fs::read(&q.media[1].path).unwrap(), std::fs::read(&q.media[2].path).unwrap()), (b"first".to_vec(), b"second".to_vec()));
        assert_eq!(q.media[3].path, dir.join("in/gone.mp3"));
        let (x, y) = (&p.tracks[0].clips, &q.tracks[0].clips);
        assert!(x.len() == y.len() && x.iter().zip(y).all(|(a, b)| (a.start, a.duration, a.id) == (b.start, b.duration, b.id)));
        assert!(y.iter().all(|c| c.look.lut.as_ref().unwrap().starts_with(&into) && c.look.lut.as_ref().unwrap().is_file()));
        // a second time: next to the first
        let Done::Unpacked(g) = unpack(&out, &what, &into, &Job::default()).unwrap() else { panic!() };
        assert_eq!(g, into.join("Vakantie 2").join("Vakantie.camtux"));
        // called off: nothing stays
        let job = Job::default();
        job.cancel.store(true, Ordering::Relaxed);
        assert_eq!(unpack(&out, &what, &into, &job).unwrap_err().to_string(), CANCELLED);
        assert!(pack(q, &dir.join("x.camtux"), &job).is_err());
        assert_eq!(std::fs::read_dir(&into).unwrap().count(), 2);
        assert!(!dir.join("x.camtux").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A zip someone made by hand, and one that wants to write elsewhere.
    #[test]
    fn other_zip_files() {
        let dir = std::env::temp_dir().join(format!("camtux-zips-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut p = Project::default();
        let id = p.new_id();
        p.media.push(MediaItem { id, path: "C:\\Users\\b\\Videos\\clip.mp3".into(), kind: MediaKind::Audio, duration: 3.0, width: 0, height: 0, has_audio: true, cursor_log: None, cursor_layer: false });
        let make = |name: &str, files: &[(&str, &[u8])]| {
            let f = dir.join(name);
            let mut z = zip::ZipWriter::new(File::create(&f).unwrap());
            for (n, d) in files {
                z.start_file(*n, SimpleFileOptions::default()).unwrap();
                z.write_all(d).unwrap();
            }
            z.finish().unwrap();
            f
        };
        let json = serde_json::to_vec(&p).unwrap();
        let f = make("by hand.zip", &[("stuff/my film.camtux", &json), ("stuff/clip.mp3", b"abc"), ("../../evil.mp3", b"no"), ("stuff/run.exe", b"no")]);
        let into = dir.join("out");
        let Done::Unpacked(g) = unpack(&f, &look_into(&f).unwrap(), &into, &Job::default()).unwrap() else { panic!() };
        let q = Project::load(&g).unwrap();
        assert_eq!(q.media[0].path, into.join("by hand").join("stuff").join("clip.mp3"));
        assert!(!dir.join("evil.mp3").exists() && !dir.parent().unwrap().join("evil.mp3").exists() && !into.join("by hand/stuff/run.exe").exists());
        let f = make("nothing.zip", &[("a.mp3", b"abc")]);
        assert!(look_into(&f).unwrap_err().to_string().contains("no CamTux project"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
