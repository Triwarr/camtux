//! ffmpegs that are started before anyone needs them.
//!
//! On some computers every program takes seconds to start (a virus scanner
//! reads all of it each time). There, a few ffmpegs wait with everything
//! loaded for the one thing they don't know yet: which file, and from where.
//! They read that from their input. On other computers none of this is used.

use std::io::Write;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// From how many seconds a start is slow.
const SLOW: f64 = 0.4;
/// Most that wait at a time, and most of one kind.
const MOST: usize = 10;
const EACH: usize = 4;

/// What one that waits knows already.
#[derive(Clone, Debug, PartialEq)]
pub struct Order {
    /// (after the general ones; the input comes from `pipe:0`)
    pub args: Vec<String>,
    /// For the preview: it gives way to the picture and the interface.
    pub preview: bool,
}

impl Order {
    fn command(&self) -> Command {
        let mut c = if self.preview { crate::media::ffmpeg_for_preview() } else { crate::media::ffmpeg() };
        c.args(&self.args).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null());
        c
    }
}

static WAITING: Mutex<Vec<(Order, Child)>> = Mutex::new(vec![]);
/// Those that are being started now.
static COMING: Mutex<Vec<Order>> = Mutex::new(vec![]);
/// Milliseconds one start takes, + 1; 0: not known.
static TAKES: AtomicU32 = AtomicU32::new(0);

fn waiting() -> MutexGuard<'static, Vec<(Order, Child)>> {
    WAITING.lock().unwrap_or_else(|e| e.into_inner())
}

/// Is starting a program slow here?
pub fn needed() -> bool {
    TAKES.load(Ordering::Relaxed) as f64 / 1000.0 > SLOW
}

/// Find out how long it takes, in the background, and if it is long, have the
/// first ones started.
pub fn look() {
    std::thread::spawn(|| {
        // (the first start after a while is slow everywhere)
        let once = || {
            let t = Instant::now();
            crate::media::tool_available("ffmpeg").then(|| t.elapsed())
        };
        let (Some(a), Some(b)) = (once(), once()) else { return };
        let takes = a.min(b);
        crate::log::note(format!("starting ffmpeg takes {:.2} s", takes.as_secs_f64()));
        set(takes);
        if needed() {
            keep(&sound(48000));
            keep(&sound(48000));
        }
    });
}

pub fn set(takes: Duration) {
    TAKES.store(takes.as_millis() as u32 + 1, Ordering::Relaxed);
}

/// Start one more that waits for this kind of order.
pub fn keep(o: &Order) {
    if !needed() {
        return;
    }
    let o = o.clone();
    std::thread::spawn(move || {
        let same = |w: &[(Order, Child)]| w.iter().filter(|w| w.0 == o).count();
        {
            let w = waiting();
            let mut coming = COMING.lock().unwrap_or_else(|e| e.into_inner());
            if same(&w) + coming.iter().filter(|c| **c == o).count() >= EACH {
                return;
            }
            coming.push(o.clone());
        }
        let c = crate::system::spawn_helper(o.command());
        let mut w = waiting();
        let mut coming = COMING.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(i) = coming.iter().position(|c| *c == o) {
            coming.remove(i);
        }
        drop(coming);
        let Ok(c) = c else { return };
        w.push((o.clone(), c));
        // too many: one for a picture of another size goes first, never a
        // sound that will be asked for again
        let old = (w.len() > MOST).then(|| {
            let i = w.iter().position(|w| w.0.preview && w.0 != o).unwrap_or(0);
            w.remove(i)
        });
        drop(w);
        if let Some((_, c)) = old {
            end(c);
        }
    });
}

fn end(mut c: Child) {
    let _ = c.kill();
    let _ = c.wait();
}

/// Give `order` to one that waits. None: there is none; start one as ever.
/// Either way there will be another one next time.
pub fn start(o: &Order, order: &str) -> Option<Child> {
    if !needed() {
        return None;
    }
    let got = loop {
        let mut w = waiting();
        // (the one that has been waiting longest has everything loaded)
        let Some(i) = w.iter().position(|w| w.0 == *o) else { break None };
        let (_, mut c) = w.remove(i);
        drop(w);
        // (ended meanwhile: the next one)
        if !matches!(c.try_wait(), Ok(None)) {
            continue;
        }
        #[cfg(test)]
        let order = if tests::SPOIL.load(Ordering::Relaxed) { "nonsense" } else { order };
        let told = c.stdin.take().is_some_and(|mut s| s.write_all(order.as_bytes()).is_ok());
        if told {
            break Some(c);
        }
        end(c);
    };
    keep(o);
    got
}

/// Let them all go.
#[cfg(test)]
pub fn let_go() {
    let all: Vec<_> = waiting().drain(..).collect();
    all.into_iter().for_each(|(_, c)| end(c));
}

// ---------------------------------------------------------------- the picture

/// One that will show a video through `filter`.
pub fn picture(filter: &str) -> Order {
    let a = ["-copyts", "-f", "concat", "-safe", "0", "-protocol_whitelist", crate::media::PROTOCOLS, "-i", "pipe:0", "-an", "-sn", "-vf", filter, "-f", "rawvideo", "-"];
    Order { args: a.iter().map(|s| s.to_string()).collect(), preview: true }
}

/// Which video, and from where. None: it has to be opened the ordinary way.
pub fn which_picture(path: &Path, start: f64) -> Option<String> {
    let (p, begins) = plain(path, &["mp4", "mov", "m4v", "mkv", "webm"])?;
    let start = start + begins;
    Some(format!("ffconcat version 1.0\nfile 'file:{}'\ninpoint {start:.6}\n", p.replace('\'', "'\\''")))
}

/// Its name, and the time it begins at. (Only kinds of files that find any
/// moment exactly; and a line can't have a line break in it.)
fn plain<'a>(path: &'a Path, kinds: &[&str]) -> Option<(&'a str, f64)> {
    let known = path.extension().is_some_and(|e| kinds.iter().any(|k| e.eq_ignore_ascii_case(k)));
    let p = path.to_str().filter(|p| known && !p.contains(['\n', '\r']))?;
    Some((p, crate::media::begins_at(path)?))
}

// ---------------------------------------------------------------- the sound

/// One that will play a mix.
pub fn sound(rate: u32) -> Order {
    let how = if crate::export::ffmpeg_major() >= 7 { "-/filter_complex" } else { "-filter_complex_script" };
    let rate = rate.to_string();
    let a = [how, "pipe:0", "-map", "[aout]", "-f", "s16le", "-ar", &rate, "-ac", "2", "-"];
    Order { args: a.iter().map(|s| s.to_string()).collect(), preview: false }
}

/// A value inside a filter graph, whatever is in it.
fn quoted(s: &str) -> String {
    let with = |s: &str, special: &str| s.chars().flat_map(|c| special.contains(c).then_some('\\').into_iter().chain([c])).collect::<String>();
    with(&with(s, "\\':"), "\\'[],;")
}

/// The mix with its files inside, instead of as inputs of their own. (Some
/// kinds of files begin a millisecond apart this way: nobody hears that, and
/// exports are never made with it.)
pub fn which_sound(g: &crate::export::AudioGraph) -> Option<String> {
    // (as `audio_graph` writes them)
    const EACH: usize = 8;
    let mut f = g.filter.clone();
    for (i, a) in g.inputs.chunks(EACH).enumerate() {
        let [ss, from, t, secs, w, protocols, input, path] = a else { return None };
        if (ss.to_str()?, t.to_str()?, w.to_str()?, input.to_str()?) != ("-ss", "-t", "-protocol_whitelist", "-i") {
            return None;
        }
        let (from, secs) = (from.to_str()?, secs.to_str()?);
        // (CamTux's own click sounds begin at 0)
        let click = Path::new(path).to_str().filter(|_| crate::export::is_click(Path::new(path))).map(|p| (p, 0.0));
        let (path, begins) = click.or_else(|| plain(Path::new(path), &["mp4", "mov", "m4v", "m4a", "wav", "mp3", "flac", "ogg", "opus", "mkv", "webm"]))?;
        // (its times are those in the file)
        let zero = from.parse::<f64>().ok()? + begins;
        let was = format!("[{i}:a]");
        if f.matches(&was).count() != 1 {
            return None;
        }
        let file = quoted(path);
        let only = quoted(&format!("protocol_whitelist={}", protocols.to_str()?));
        f = f.replacen(&was, &format!("amovie=filename={file}:seek_point={from}:streams=a\\\\:0:format_opts={only},asetpts=round(PTS-{zero:.6}/TB),atrim=0:{secs},"), 1);
    }
    Some(f)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;

    /// (the tests of this module change what all of them see)
    pub static ONE: Mutex<()> = Mutex::new(());

    /// Every order is one that can't be followed.
    pub static SPOIL: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

    /// One that fails with its order: the picture and the sound come anyway,
    /// from one that is started as ever.
    #[test]
    fn one_that_fails_is_started_again() {
        let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
        let dir = std::env::temp_dir().join(format!("camtux-warm-fail-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let v = dir.join("a.mp4");
        assert!(crate::media::ffmpeg().args(["-y", "-f", "lavfi", "-i", "color=white:s=320x180:r=30:d=3", "-f", "lavfi", "-i", "sine=300:d=3", "-c:v", "libx264", "-pix_fmt", "yuv420p"]).arg(&v).status().unwrap().success());
        let m = crate::media::probe(&v, 1).unwrap();
        set(Duration::from_secs(5));
        // (over again whatever happens here: the other tests see it, too)
        struct Over;
        impl Drop for Over {
            fn drop(&mut self) {
                SPOIL.store(false, Ordering::Relaxed);
            }
        }
        let over = Over;
        SPOIL.store(true, Ordering::Relaxed);
        for _ in 0..2 {
            // (the first one asks for one that waits, the second gets it)
            // (white, as near as this processor's way of counting gets)
            let white = crate::render::first_pixel(&v, 1.0);
            assert!(white.is_some_and(|x| x >= 250), "{white:?}");
            let t = Instant::now();
            while waiting().is_empty() {
                assert!(t.elapsed().as_secs() < 20);
                std::thread::sleep(Duration::from_millis(5));
            }
        }
        let mut p = crate::model::Project { media: vec![m], ..Default::default() };
        let c = p.make_clip(crate::model::ClipContent::Media { media_id: 1 }, 0.0, 3.0);
        p.tracks[0].clips.push(c);
        keep(&sound(48000));
        let t = Instant::now();
        while !waiting().iter().any(|w| !w.0.preview) {
            assert!(t.elapsed().as_secs() < 20);
            std::thread::sleep(Duration::from_millis(5));
        }
        let got = crate::player::tests::decoded(crate::export::audio_graph(&p, 0.0, 0.5, 0), 0.5, 48000);
        drop(over);
        assert!(got.iter().any(|s| s[0].abs() > 0.05), "silence");
        set(Duration::ZERO);
        let_go();
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn all(mut c: Child) -> Vec<u8> {
        let mut v = vec![];
        c.stdout.take().unwrap().read_to_end(&mut v).unwrap();
        let _ = c.wait();
        v
    }

    /// One that waited gives exactly what one that is started for it gives:
    /// every picture and every sample, whatever the file is called.
    #[test]
    fn those_that_wait_give_the_same() {
        let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
        let dir = std::env::temp_dir().join(format!("camtux-warm-{}", std::process::id())).join(if cfg!(windows) { "it's [a], b; é" } else { "it's [a], b; c: \\ é" });
        std::fs::create_dir_all(&dir).unwrap();
        set(Duration::from_secs(5));
        for name in ["it's.mp4", "a, 'b'.mkv", "later.mp4"] {
            let v = dir.join(name);
            assert!(crate::media::ffmpeg().args(["-y", "-f", "lavfi", "-i", "testsrc2=s=320x180:r=30:d=8", "-f", "lavfi", "-i", "sine=300:d=8", "-f", "lavfi", "-i", "sine=900:d=8", "-output_ts_offset", if name == "later.mp4" { "0.7" } else { "0" }, "-map", "0", "-map", "1", "-map", "2", "-c:v", "libx264", "-g", "70", "-pix_fmt", "yuv420p", "-c:a", "aac", "-ac:a:1", "2"]).arg(&v).status().unwrap().success());
            let mut m = crate::media::probe(&v, 1).unwrap();
            eprintln!("WARM {name} begins at {:?}", crate::media::begins_at(&v));
            for from in [0.0, 3.21] {
                let filter = format!("{},fps=30:start_time=0,scale=64:36,format=rgba,trim=end_frame=20", crate::media::HOLD_LAST);
                let o = picture(&filter);
                let warm = all(o_start(&o, &which_picture(&v, from).unwrap()));
                let mut c = crate::media::ffmpeg();
                c.args(["-noaccurate_seek", "-ss", &from.to_string(), "-i"]).arg(&v).args(["-an", "-vf", &filter, "-f", "rawvideo", "-"]);
                let cold = c.output().unwrap().stdout;
                assert_eq!((warm.len(), warm == cold), (20 * 64 * 36 * 4, true), "{name} from {from}");
                // the sound: two pieces, one of them changed
                let mut p = crate::model::Project::default();
                m.id = 1;
                p.media = vec![m.clone()];
                for (at, s) in [(0.0, 3.0), (4.0, 5.0)] {
                    let mut c = p.make_clip(crate::model::ClipContent::Media { media_id: 1 }, at, 2.5);
                    (c.src_in, c.speed, c.fade_in) = (s, if at > 0.0 { 1.2 } else { 1.0 }, 0.2);
                    p.tracks[0].clips.push(c);
                }
                let g = crate::export::audio_graph(&p, from / 2.0, 6.5, 0);
                let warm = all(o_start(&sound(48000), &which_sound(&g).unwrap()));
                let mut c = crate::media::ffmpeg();
                c.args(&g.inputs).args(["-filter_complex", &g.filter, "-map", "[aout]", "-f", "s16le", "-ar", "48000", "-ac", "2", "-"]);
                let cold = c.output().unwrap().stdout;
                assert!(cold.len() > 100_000 && cold.iter().any(|b| *b != 0));
                // (a start in the middle of a file is rounded to a sample)
                let of = |v: &[u8]| v.as_chunks::<4>().0.iter().map(|b| i16::from_le_bytes([b[0], b[1]]) as i32).collect::<Vec<_>>();
                let (a, b) = (of(&warm), of(&cold));
                let most = if name.ends_with("mkv") { 50 } else { 1 };
                // (a changed speed makes more of a millisecond: only the first
                // piece is looked at then)
                let to = if most > 1 { ((2.4 - from / 2.0) * 48000.0) as usize } else { a.len() - 2000 };
                let off = (-most..=most).map(|s: isize| (12000..to).map(|i| (a[i] - b[i.strict_add_signed(s)]).abs()).max().unwrap()).min().unwrap();
                assert!(a.len() == b.len() && off < 250, "{name} from {from}: {} and {} samples, {off} off", a.len(), b.len());
            }
        }
        // a kind of file that isn't exact is left to the ordinary way
        let ts = dir.join("later.ts");
        assert!(crate::media::ffmpeg().args(["-y", "-f", "lavfi", "-i", "testsrc2=s=320x180:r=30:d=2", "-c:v", "libx264"]).arg(&ts).status().unwrap().success());
        crate::media::probe(&ts, 1).unwrap();
        assert_eq!(which_picture(&ts, 0.0), None);
        set(Duration::ZERO);
        let_go();
        let _ = std::fs::remove_dir_all(dir.parent().unwrap());
    }

    fn o_start(o: &Order, what: &str) -> Child {
        keep(o);
        let t = Instant::now();
        while !waiting().iter().any(|w| w.0 == *o) {
            assert!(t.elapsed().as_secs() < 20);
            std::thread::sleep(Duration::from_millis(5));
        }
        start(o, what).unwrap()
    }
}
