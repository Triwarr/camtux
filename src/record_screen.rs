//! How the picture of a screen is written while it is recorded.
//!
//! A processor does up to Full HD at 60 pictures a second by itself. Beyond
//! that the graphics card is asked first, if it has an encoder that works.
//! Whatever is chosen, there is always the plain way to fall back on: a
//! recorder that stops within seconds is started again with that.

use super::*;
use std::cell::Cell;

/// The colours every player shows the same way.
const LOOK: &str = "scale=out_color_matrix=bt709:out_range=tv,format=yuv420p,setparams=color_primaries=bt709:color_trc=bt709:colorspace=bt709:range=tv";

/// A key frame every second. And the pieces of a paused recording can only be
/// joined when they count time in the same steps, whatever frame rate a busy
/// screen seemed to have.
const ALWAYS: [&str; 12] = ["-force_key_frames", "expr:gte(t,n_forced)", "-colorspace", "bt709", "-color_primaries", "bt709", "-color_trc", "bt709", "-color_range", "tv", "-video_track_timescale", "90000"];

/// ffmpeg's part about encoding a screen.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Encoder {
    /// Before the inputs.
    pub before: Vec<String>,
    /// What a graphics card wants after the last filter.
    card: String,
    pub args: Vec<String>,
    pub name: &'static str,
}

impl Encoder {
    /// The filters for a picture of the screen.
    pub(super) fn filter(&self) -> String {
        format!("{LOOK}{}", self.card)
    }
    /// The same for pictures that have their final colours already.
    #[cfg(target_os = "linux")]
    pub(super) fn filter_yuv(&self) -> String {
        format!("format=yuv420p{}", self.card)
    }
}

fn strings(a: &[&str]) -> Vec<String> {
    a.iter().map(|s| s.to_string()).collect()
}

/// Pictures the processor (x264) encodes, `quick`: with less care.
fn x264(quick: bool) -> Encoder {
    let (preset, crf) = if quick { ("ultrafast", "18") } else { ("veryfast", "20") };
    let args = [&["-c:v", "libx264", "-preset", preset, "-tune", "zerolatency", "-crf", crf][..], &ALWAYS].concat();
    Encoder { before: vec![], card: String::new(), args: strings(&args), name: "x264" }
}

/// Pixels a second.
fn rate(w: u32, h: u32, fps: u32) -> u64 {
    w as u64 * h as u64 * fps as u64
}

/// (what Full HD at 60 is, and a little)
const MUCH: u64 = 1920 * 1080 * 61;

/// Without asking a graphics card for anything.
pub(super) fn plain(w: u32, h: u32, fps: u32) -> Encoder {
    let cores = std::thread::available_parallelism().map_or(4, |c| c.get()) as u64;
    // (one core encodes about 50 million pixels a second carefully; the
    // program that is recorded wants some, too)
    x264(rate(w, h, fps) > cores * 50_000_000)
}

/// The best this computer has for a screen of this size.
pub(super) fn best(w: u32, h: u32, fps: u32) -> Encoder {
    if rate(w, h, fps) > MUCH
        && let Some((before, card, args, name)) = crate::export::card_for_screen((w & !1, h & !1, fps))
    {
        return Encoder { before, card, args: [args, strings(&ALWAYS)].concat(), name };
    }
    plain(w, h, fps)
}

/// Remembers when a recorder was started: one that is started again within
/// moments gets the plain way.
#[derive(Default)]
pub(super) struct Starts(Cell<Option<Instant>>);

impl Starts {
    pub(super) fn hurried(&self) -> bool {
        self.0.replace(Some(Instant::now())).is_some_and(|t| t.elapsed() < Duration::from_secs(3))
    }
}

/// What to say when far fewer pictures were recorded than asked for.
pub(super) fn too_slow(got: f64, asked: u32) -> Option<String> {
    (got < asked as f64 * 0.7).then(|| format!("The screen was recorded at about {:.0} pictures a second instead of {asked}: the computer couldn't keep up. A smaller area or a lower frame rate helps.", got))
}

/// Pictures a second in a recorded file.
pub(super) fn pictures_a_second(f: &Path) -> Option<f64> {
    let mut c = crate::media::ffprobe();
    c.args(["-v", "error", "-select_streams", "v:0", "-show_entries", "stream=avg_frame_rate,duration", "-of", "default=nw=1"]).arg(f);
    let o = crate::system::run(c).ok()?;
    let s = String::from_utf8_lossy(&o.stdout).to_string();
    let get = |k: &str| s.lines().find_map(|l| l.trim().strip_prefix(k)?.strip_prefix('=').map(str::to_string));
    let (n, d) = get("avg_frame_rate")?.split_once('/').and_then(|(n, d)| Some((n.parse::<f64>().ok()?, d.parse::<f64>().ok()?)))?;
    let secs: f64 = get("duration")?.parse().ok()?;
    (secs > 2.0 && d > 0.0).then_some(n / d)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn large_screens_get_a_quick_encoder() {
        // up to Full HD at 60 no card is asked
        assert_eq!(best(1920, 1080, 60).name, "x264");
        let cores = std::thread::available_parallelism().unwrap().get() as u64;
        let p = plain(3840, 2160, 60).args.join(" ");
        assert_eq!(p.contains("ultrafast"), cores < 10, "{p}");
        assert!(plain(1280, 720, 30).args.join(" ").contains("veryfast"));
        for e in [plain(3840, 2160, 60), best(3840, 2160, 60)] {
            assert!(e.args.join(" ").contains("-video_track_timescale 90000") && e.filter().contains("bt709"));
        }
        let s = Starts::default();
        assert!(!s.hurried() && s.hurried());
        assert!(too_slow(16.0, 60).unwrap().contains("16 pictures a second instead of 60"));
        assert!(too_slow(58.0, 60).is_none() && too_slow(29.97, 30).is_none());
    }

    /// Both ways of x264 give colours that are right, and files that can be
    /// joined with their own kind but aren't with the other.
    #[test]
    fn encoders_keep_the_colours() {
        let d = std::env::temp_dir().join(format!("camtux-screen-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let mut hashes = vec![];
        for (i, e) in [x264(false), x264(true), x264(true)].iter().enumerate() {
            let f = d.join(format!("{i}.mp4"));
            assert!(crate::media::ffmpeg().args(["-y"]).args(&e.before).args(["-f", "lavfi", "-i", "color=0x2080e0:s=640x360:r=60:d=3,format=bgra", "-vf", &e.filter()]).args(&e.args).args(["-movflags", mp4_flags()]).arg(&f).status().unwrap().success());
            let (_, _, px) = crate::media::grab_frame(&f, 1.0, 640, 360).unwrap();
            for (a, b) in px[..3].iter().zip([0x20, 0x80, 0xe0]) {
                assert!((*a as i32 - b).abs() < 5, "{i}: {:?}", &px[..3]);
            }
            assert!((pictures_a_second(&f).unwrap() - 60.0).abs() < 0.5);
            hashes.push(pause::kind_of_stream(&f).unwrap());
        }
        assert!(hashes[1] == hashes[2] && hashes[0] != hashes[1], "{hashes:?}");
        std::fs::remove_dir_all(&d).unwrap();
    }
}
