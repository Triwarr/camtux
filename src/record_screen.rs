//! How the picture of a screen is written while it is recorded.
//!
//! A processor does up to Full HD at 60 pictures a second by itself. Beyond
//! that the graphics card is asked first, if it has an encoder that works.
//! Whatever is chosen, there is always the plain way to fall back on: a
//! recorder that stops within seconds is started again with that.
//!
//! On Windows the pictures may never leave the graphics card, from the screen
//! to the encoder ([`stays_on_card`]). As cards and their drivers differ, that
//! is tried out first: whether the colours are right, and how many pictures a
//! second it really makes ([`looks_right`], [`speed`],
//! [`quickest`]).

use super::*;

/// The colours every player shows the same way.
const LOOK: &str = "scale=out_color_matrix=bt709:out_range=tv,format=yuv420p,setparams=color_primaries=bt709:color_trc=bt709:colorspace=bt709:range=tv";

/// What pictures that were converted by the graphics card are.
#[cfg(any(windows, test))]
const THOSE_ARE: &str = "setparams=color_primaries=bt709:color_trc=bt709:colorspace=bt709:range=tv";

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
    /// The pictures come from a graphics card and stay there.
    #[cfg(any(windows, test))]
    pub stays: bool,
    /// Its colours have to be looked at on a screen that has some.
    #[cfg(any(windows, test))]
    pub unsure: bool,
    pub args: Vec<String>,
    pub name: &'static str,
}

impl Encoder {
    /// The filters for a picture of the screen.
    pub(super) fn filter(&self) -> String {
        #[cfg(any(windows, test))]
        if self.stays {
            return format!("{},{THOSE_ARE}", self.card);
        }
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
    Encoder { before: vec![], card: String::new(), #[cfg(any(windows, test))] stays: false, #[cfg(any(windows, test))] unsure: false, args: strings(&args), name: "x264" }
}

/// Pixels a second.
fn rate(w: u32, h: u32, fps: u32) -> u64 {
    w as u64 * h as u64 * fps as u64
}

/// (what Full HD at 60 is, and a little)
const MUCH: u64 = 1920 * 1080 * 61;

/// Does so many pixels a second need more than a processor with so many
/// threads? (A laptop would manage Full HD at 60, but with little left for the
/// program that is recorded, and for the sound.)
fn heavy(rate: u64, threads: u64) -> bool {
    rate > if threads <= 8 { 1920 * 1080 * 40 } else { MUCH }
}

fn threads() -> u64 {
    std::thread::available_parallelism().map_or(4, |c| c.get()) as u64
}

/// Without asking a graphics card for anything.
pub(super) fn plain(w: u32, h: u32, fps: u32) -> Encoder {
    let cores = threads();
    // (one core encodes about 50 million pixels a second carefully; the
    // program that is recorded wants some, too)
    x264(rate(w, h, fps) > cores * 50_000_000)
}

/// The best this computer has for a screen of this size.
pub(super) fn best(w: u32, h: u32, fps: u32) -> Encoder {
    if heavy(rate(w, h, fps), threads())
        && let Some((before, card, args, name)) = crate::export::card_for_screen((w & !1, h & !1, fps))
    {
        return Encoder { before, card, #[cfg(any(windows, test))] stays: false, #[cfg(any(windows, test))] unsure: false, args: [args, strings(&ALWAYS)].concat(), name };
    }
    plain(w, h, fps)
}

/// Does a screen of this size need more than the processor?
#[cfg(any(windows, test))]
pub(super) fn much(w: u32, h: u32, fps: u32) -> bool {
    heavy(rate(w, h, fps), threads())
}

/// Pictures of a screen that hangs on a card made by `maker` are converted
/// and encoded there, without ever being fetched. All the ways to do that.
#[cfg(any(windows, test))]
pub(super) fn stays_on_card(maker: u32, w: u32, h: u32, fps: u32) -> Vec<Encoder> {
    let ways = crate::export::card_for_its_own(maker, (w & !1, h & !1, fps));
    ways.into_iter().map(|((before, card, args, name), unsure)| Encoder { before, card, stays: true, unsure, args: [args, strings(&ALWAYS)].concat(), name }).collect()
}

/// ffmpeg's options for filters that work at the same time, each on a thread of
/// its own: while one picture is converted the next is taken already. The
/// screen (`source`, which gets the pictures a second) is looked at twice as
/// often as it has to be, and the first picture in each moment is kept: so a
/// late one costs nothing. (Needs ffmpeg 7.1; nothing is repeated to fill gaps.
/// The encoder shouldn't think that it gets twice as many: hence `strip_fps`.)
#[cfg(any(windows, test))]
pub(super) fn side_by_side(source: impl Fn(u32) -> String, fps: u32, steps: &[&str]) -> Vec<String> {
    let mut v = strings(&["-filter_complex", &format!("{},select='isnan(prev_selected_t)+gt(floor(t*{fps}+0.5),floor(prev_selected_t*{fps}+0.5))',setpts=PTS:strip_fps=1[s0]", source(fps * 2))]);
    for (i, step) in steps.iter().enumerate() {
        v.extend(strings(&["-filter_complex", &format!("[s{i}]{step}[s{}]", i + 1)]));
    }
    v.extend(strings(&["-map", &format!("[s{}]", steps.len()), "-fps_mode", "vfr", "-enc_time_base", &format!("1:{fps}")]));
    v
}

/// How long a way of recording may take to be tried out.
#[cfg(any(windows, test))]
const TRIAL: Duration = Duration::from_secs(8);

#[cfg(any(windows, test))]
fn ran(c: Command) -> Result<Vec<u8>, String> {
    match crate::media::output_within(c, TRIAL) {
        Ok(o) if o.status.success() => Ok(o.stdout),
        Ok(o) => Err(String::from_utf8_lossy(&o.stderr).lines().next().unwrap_or("no reason given").to_string()),
        Err(e) => Err(e.to_string()),
    }
}

/// Does one picture of `source` (a filter) look the same through this encoder
/// as it does by itself? `fetch`: what brings it into the computer's memory.
#[cfg(any(windows, test))]
pub(super) fn looks_right(before: &[String], source: &str, fetch: &str, enc: &Encoder) -> Result<(), String> {
    // (first the colours, then the size: at once shifts them a little)
    const SMALL: &str = "scale=flags=accurate_rnd+full_chroma_int,format=rgb24,scale=64:36:flags=area,format=rgb24";
    let out = crate::export::TempFile(crate::export::temp_name("mp4"));
    let mut c = crate::media::ffmpeg();
    c.arg("-y").args(before).args(["-filter_complex", &format!("{source},split[a][b];[a]{fetch}{SMALL}[p];[b]{}[v]", enc.filter())]);
    c.args(["-map", "[v]"]).args(&enc.args).args(["-frames:v", "1"]).arg(&out.0);
    c.args(["-map", "[p]", "-frames:v", "1", "-f", "rawvideo", "-"]);
    let is = ran(c)?;
    let mut c = crate::media::ffmpeg();
    c.arg("-i").arg(&out.0).args(["-frames:v", "1", "-vf", SMALL, "-f", "rawvideo", "-"]);
    let became = ran(c)?;
    if is.len() != 64 * 36 * 3 || became.len() != is.len() {
        return Err("no picture came out".into());
    }
    // (grey is grey with any colours)
    let colourful = is.chunks(3).filter(|p| p.iter().max().unwrap() - p.iter().min().unwrap() > 60).count() * 100 / (64 * 36);
    if enc.unsure && colourful < 2 {
        return Err("too little colour on the screen to tell whether it is right".into());
    }
    let off = is.iter().zip(&became).map(|(a, b)| a.abs_diff(*b) as f64).sum::<f64>() / is.len() as f64;
    // (a mostly grey screen shows wrong colours in a few places only)
    let bad = is.iter().zip(&became).filter(|(a, b)| a.abs_diff(**b) > 16).count() * 100 / is.len();
    if off > 3.0 || bad > 0 { Err(format!("its colours are off by {off:.1}, {bad}% by much")) } else { Ok(()) }
}

/// How many pictures a second a recorder really makes. (The first moments,
/// in which the encoder is set up, don't count.)
#[cfg(any(windows, test))]
pub(super) fn speed(input: &[String], enc: &Encoder) -> Result<f64, String> {
    const FROM: f64 = 0.8;
    const TO: f64 = 2.3;
    let out = crate::export::TempFile(crate::export::temp_name("mp4"));
    let mut c = crate::media::ffmpeg();
    c.arg("-y").args(&enc.before).args(input).args(&enc.args).args(["-t", "2.4"]);
    if !input.iter().any(|a| a == "-fps_mode") {
        // (none may be repeated to fill the gaps)
        c.args(["-fps_mode", "passthrough"]);
    }
    c.arg(&out.0);
    ran(c)?;
    let mut c = crate::media::ffprobe();
    c.args(["-v", "error", "-select_streams", "v:0", "-show_entries", "packet=pts_time", "-of", "csv=p=0"]).arg(&out.0);
    let said = String::from_utf8_lossy(&ran(c)?).to_string();
    let n = said.lines().filter_map(|l| l.trim().trim_end_matches(',').parse::<f64>().ok()).filter(|t| (FROM..TO).contains(t)).count();
    Ok(n as f64 / (TO - FROM))
}

/// How many pictures a second come through filters alone, without an encoder.
/// For the log: it shows which step is slow.
#[cfg(any(windows, test))]
pub(super) fn speed_alone(input: &[String]) -> Result<f64, String> {
    let mut c = crate::media::ffmpeg();
    c.args(input).args(["-t", "2", "-f", "null", "-progress", "pipe:1", "-"]);
    let said = String::from_utf8_lossy(&ran(c)?).to_string();
    let n = said.lines().rev().find_map(|l| l.strip_prefix("frame=")?.trim().parse::<f64>().ok()).ok_or("no count")?;
    Ok(n / 2.0)
}

/// Is that as good as what was asked for?
#[cfg(any(windows, test))]
pub(super) fn keeps_up(rate: f64, asked: u32) -> bool {
    rate >= asked as f64 * 0.97
}

/// Tries ways of recording one after the other, until one keeps up or `hurry`
/// says that somebody is waiting, and gives the quickest (by its number) with
/// its speed. Even in a hurry it goes on until something works.
#[cfg(any(windows, test))]
pub(super) fn quickest(n: usize, asked: u32, hurry: impl Fn() -> bool, mut speed: impl FnMut(usize) -> Option<f64>) -> Option<(usize, f64)> {
    let mut best: Option<(usize, f64)> = None;
    for i in 0..n {
        if let Some((_, b)) = best && (keeps_up(b, asked) || hurry()) {
            break;
        }
        // (a later one has to be clearly better)
        if let Some(v) = speed(i) && best.is_none_or(|(_, b)| v > b * 1.03) {
            best = Some((i, v));
        }
    }
    best
}

/// What to say when far fewer pictures were recorded than asked for.
pub(super) fn too_slow(got: f64, asked: u32) -> Option<String> {
    (got < asked as f64 * 0.92).then(|| format!("The screen was recorded at about {:.0} pictures a second instead of {asked}: the computer couldn't keep up. A smaller area or a lower frame rate helps.", got))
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
        // up to Full HD at 60 no card is asked (except by a small processor)
        if threads() > 8 {
            assert_eq!(best(1920, 1080, 60).name, "x264");
        }
        assert!(!much(1920, 1080, 30) && much(2560, 1440, 60));
        let hd = rate(1920, 1080, 60);
        assert!(!heavy(hd, 20) && heavy(hd, 8) && !heavy(hd / 2, 8) && heavy(hd * 4, 20));
        let cores = std::thread::available_parallelism().unwrap().get() as u64;
        let p = plain(3840, 2160, 60).args.join(" ");
        assert_eq!(p.contains("ultrafast"), cores < 10, "{p}");
        assert!(plain(1280, 720, 30).args.join(" ").contains("veryfast"));
        for e in [plain(3840, 2160, 60), best(3840, 2160, 60)] {
            assert!(e.args.join(" ").contains("-video_track_timescale 90000") && e.filter().contains("bt709"));
        }
        assert!(too_slow(16.0, 60).unwrap().contains("16 pictures a second instead of 60"));
        assert!(too_slow(48.5, 60).is_some() && too_slow(52.0, 60).is_some());
        assert!(too_slow(58.0, 60).is_none() && too_slow(29.97, 30).is_none());
    }

    /// A way of recording is only taken when it shows what is there, and as
    /// fast as it really is.
    #[test]
    fn ways_of_recording_are_tried_out() {
        let source = "testsrc2=s=640x360:r=30,format=bgra";
        let on = |card: &str| Encoder { card: card.into(), stays: true, ..plain(640, 360, 30) };
        let right = on("scale=out_color_matrix=bt709:out_range=tv,format=nv12");
        looks_right(&[], source, "", &right).unwrap();
        // the wrong brightness, the wrong colours, and nothing at all
        for (bad, why) in [("lutrgb=r=16+val*219/255:g=16+val*219/255:b=16+val*219/255,scale=out_color_matrix=bt709:out_range=tv,format=nv12", "colours"), ("scale=out_color_matrix=bt601:out_range=tv,format=nv12", "colours"), ("hue=h=90,scale=out_color_matrix=bt709:out_range=tv,format=nv12", "colours"), ("no_such_filter", "")] {
            let e = looks_right(&[], source, "", &on(bad)).unwrap_err();
            assert!(e.contains(why), "{bad}: {e}");
        }
        let input = |more: &str| strings(&["-filter_complex", &format!("{source}{more},{}[v]", right.filter()), "-map", "[v]"]);
        let v = speed(&input(""), &right).unwrap();
        assert!((v - 30.0).abs() < 1.5, "{v}");
        // every third picture is missing
        let v = speed(&input(",select='mod(n,3)'"), &right).unwrap();
        assert!((v - 20.0).abs() < 1.5, "{v}");
        assert!((speed_alone(&input("")).unwrap() - 30.0).abs() < 1.5);
        // whose colours nobody promises has to show some
        let unsure = Encoder { unsure: true, ..right.clone() };
        looks_right(&[], source, "", &unsure).unwrap();
        assert!(looks_right(&[], "color=0x808488:s=640x360:r=30,format=bgra", "", &unsure).unwrap_err().contains("too little colour"));
    }

    #[test]
    fn the_quickest_way_is_taken() {
        let run = |speeds: &[Option<f64>], patience: usize| {
            let tried = std::cell::Cell::new(0);
            let r = quickest(speeds.len(), 60, || tried.get() >= patience, |i| {
                tried.set(tried.get() + 1);
                speeds[i]
            });
            (r.map(|r| r.0), tried.get())
        };
        // the first that keeps up ends the search
        assert_eq!(run(&[Some(59.0), Some(60.0)], 9), (Some(0), 1));
        assert_eq!(run(&[None, Some(48.0), Some(59.5), Some(60.0)], 9), (Some(2), 3));
        // none does: the best, and the earlier one when it hardly matters
        assert_eq!(run(&[Some(50.0), Some(51.0), Some(40.0)], 9), (Some(0), 3));
        assert_eq!(run(&[Some(48.0), Some(52.0), None], 9), (Some(1), 3));
        // somebody is waiting: what is known by then, but something that works
        assert_eq!(run(&[Some(48.0), Some(52.0)], 1), (Some(0), 1));
        assert_eq!(run(&[None, None, Some(30.0), Some(60.0)], 1), (Some(2), 3));
        assert_eq!(run(&[None, None], 9), (None, 2));
    }

    /// Filters that work side by side keep one picture for each moment, however
    /// irregular they come, and make none up.
    #[test]
    fn side_by_side_keeps_every_moment() {
        let e = Encoder { card: "scale=out_color_matrix=bt709:out_range=tv,format=nv12".into(), stays: true, ..plain(640, 360, 60) };
        let f = e.filter();
        let rate = |more: &str| speed(&side_by_side(|r| format!("testsrc2=s=640x360:r={r},settb=1/1000000,{more}"), 60, &["format=bgra", &f]), &e);
        let v = match rate("setpts='PTS+random(0)*5000'") {
            // (an older ffmpeg: it isn't used)
            Err(why) if why.contains("Invalid file index") || why.contains("strip_fps") => return eprintln!("not side by side: {why}"),
            r => r.unwrap(),
        };
        assert!((v - 60.0).abs() < 1.0, "{v}");
        // a third of the time nothing came
        let v = rate("select='gt(mod(t,0.3),0.1)'").unwrap();
        assert!((39.0..45.0).contains(&v), "{v}");
    }

    /// ffmpeg knows every option of the ways that need a graphics card (which
    /// this computer may not have).
    #[test]
    fn options_for_cards_exist() {
        for maker in [0x8086, 0x1002] {
            for e in stays_on_card(maker, 3840, 2160, 60) {
                assert!(e.filter().ends_with("range=tv") && e.args.join(" ").contains("-bf 0"));
                let its = e.filter();
                let conversion = its.split(',').find(|f| f.starts_with("vpp_") || f.starts_with("scale_d3d11")).unwrap();
                let mut c = crate::media::ffmpeg();
                c.args(["-f", "lavfi", "-i", "color=s=640x360", "-vf", conversion, "-frames:v", "1", "-f", "null", "-"]);
                let said = String::from_utf8_lossy(&c.output().unwrap().stderr).to_string();
                eprintln!("{conversion}: {said}");
                // (an older ffmpeg may not have the filter: then it isn't used)
                assert!(!said.contains("Option") && !said.contains("Unable to parse"), "{said}");
                // the encoder's own
                let mut c = crate::media::ffmpeg();
                c.args(["-f", "lavfi", "-i", "color=s=640x360", "-vf", "format=nv12"]).args(&e.args).args(["-frames:v", "1", "-f", "null", "-"]);
                let said = String::from_utf8_lossy(&c.output().unwrap().stderr).to_string();
                assert!(!said.contains("Unrecognized option") && !said.contains("Option not found") && !said.contains("Unable to parse"), "{said}");
            }
        }
        assert!(stays_on_card(0x10de, 3840, 2160, 60).is_empty() && stays_on_card(0x8086, 5120, 2880, 60).is_empty());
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
