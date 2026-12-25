//! Which part of the computer makes the H.264: the processor (libx264) or an
//! encoder in the graphics card. The latter are asked for one short test
//! first; the ones that are listed but don't work (no driver, no such card)
//! are many.

use super::*;

/// What the user wants.
#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum Engines {
    /// The graphics card if it works here, else the processor.
    #[default]
    Auto,
    Hardware,
    Software,
}

/// What does it.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Engine {
    X264,
    Nvenc,
    /// The card's device, and whether its small encoder is meant (newer
    /// Intel ones have only that).
    Vaapi(PathBuf, bool),
    Qsv,
    Amf,
    /// `true`: it can be asked for a quality (Apple's own chips).
    VideoToolbox(bool),
}

/// (Cards don't go beyond this in H.264.)
const WIDEST: u32 = 4096;

impl Engine {
    pub fn name(&self) -> &'static str {
        match self {
            Engine::X264 => "x264",
            Engine::Nvenc => "NVIDIA NVENC",
            Engine::Vaapi(..) => "VAAPI",
            Engine::Qsv => "Intel Quick Sync",
            Engine::Amf => "AMD AMF",
            Engine::VideoToolbox(_) => "Apple VideoToolbox",
        }
    }

    fn encoder(&self) -> &'static str {
        match self {
            Engine::X264 => "libx264",
            Engine::Nvenc => "h264_nvenc",
            Engine::Vaapi(..) => "h264_vaapi",
            Engine::Qsv => "h264_qsv",
            Engine::Amf => "h264_amf",
            Engine::VideoToolbox(_) => "h264_videotoolbox",
        }
    }

    /// What comes before the input.
    pub(super) fn before(&self) -> Vec<String> {
        match self {
            Engine::Vaapi(dev, _) => vec!["-vaapi_device".into(), dev.to_string_lossy().into()],
            _ => vec![],
        }
    }

    /// What follows the last filter.
    pub(super) fn filter(&self) -> &'static str {
        match self {
            Engine::X264 | Engine::Nvenc | Engine::VideoToolbox(_) => "",
            Engine::Vaapi(..) => ",format=nv12,hwupload",
            Engine::Qsv | Engine::Amf => ",format=nv12",
        }
    }

    /// The encoder and its quality, on x264's scale.
    pub(super) fn args(&self, crf: u32, (w, h, fps): (u32, u32, u32)) -> Vec<String> {
        let c = |n: u32| n.min(51).to_string();
        let mut a: Vec<String> = vec!["-c:v".into(), self.encoder().into()];
        let mut add = |s: &[&str]| a.extend(s.iter().map(|s| s.to_string()));
        match self {
            Engine::X264 => add(&["-preset", "medium", "-crf", &c(crf), "-pix_fmt", "yuv420p"]),
            Engine::Nvenc => add(&["-preset", "p5", "-tune", "hq", "-rc", "vbr", "-cq", &c(crf), "-b:v", "0", "-spatial-aq", "1", "-profile:v", "high", "-pix_fmt", "yuv420p"]),
            Engine::Vaapi(_, small) => {
                add(&["-rc_mode", "CQP", "-qp", &c(crf), "-profile:v", "high"]);
                if *small {
                    add(&["-low_power", "1"]);
                }
            }
            Engine::Qsv => add(&["-preset", "medium", "-global_quality", &c(crf), "-profile:v", "high"]),
            Engine::Amf => add(&["-quality", "quality", "-rc", "cqp", "-qp_i", &c(crf), "-qp_p", &c(crf), "-qp_b", &c(crf + 2), "-profile:v", "high"]),
            // (its scale goes the other way: 65 looks like x264's 20)
            Engine::VideoToolbox(true) => add(&["-q:v", &(115.0 - 2.5 * crf as f32).round().clamp(20.0, 90.0).to_string(), "-profile:v", "high", "-pix_fmt", "yuv420p"]),
            Engine::VideoToolbox(false) => {
                // (only a bitrate: 12 Mbit/s for 1080p30 at 20, twice that for every 6 less)
                let k = w as f64 * h as f64 * fps as f64 * 0.19 * 2f64.powf((20.0 - crf as f64) / 6.0) / 1000.0;
                add(&["-b:v", &format!("{}k", (k as u64).clamp(500, 120_000)), "-profile:v", "high", "-pix_fmt", "yuv420p"]);
            }
        }
        a
    }

    /// The same for a screen that is being recorded: it has to keep up, so it
    /// takes less care.
    fn keeping_up(&self, size: (u32, u32, u32)) -> Vec<String> {
        let mut a: Vec<String> = self
            .args(20, size)
            .into_iter()
            .map(|s| match (self, s.as_str()) {
                (Engine::Nvenc, "p5") => "p3".into(),
                (Engine::Qsv, "medium") => "veryfast".into(),
                (Engine::Amf, "quality") => "speed".into(),
                _ => s,
            })
            .collect();
        // pictures that refer to later ones would make it wait, and pieces of a
        // paused recording couldn't be joined
        a.extend(["-bf".into(), "0".into()]);
        a
    }

    /// Those that may be in this computer, best first.
    fn all() -> Vec<Engine> {
        let mut v = vec![];
        if cfg!(target_os = "macos") {
            v.extend([Engine::VideoToolbox(true), Engine::VideoToolbox(false)]);
            return v;
        }
        v.push(Engine::Nvenc);
        if cfg!(windows) {
            v.extend([Engine::Qsv, Engine::Amf]);
            return v;
        }
        let mut cards: Vec<PathBuf> = std::fs::read_dir("/dev/dri").into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.file_name().is_some_and(|n| n.to_string_lossy().starts_with("renderD"))).collect();
        cards.sort();
        for small in [false, true] {
            v.extend(cards.iter().map(|c| Engine::Vaapi(c.clone(), small)));
        }
        v.extend([Engine::Qsv, Engine::Amf]);
        v
    }

    /// A short video of this size, just as an export would make it: does
    /// something come out that can be played?
    fn works(&self, size: (u32, u32, u32)) -> bool {
        let out = temp_name("mp4");
        let _out = TempFile(out.clone());
        let mut c = media::ffmpeg();
        c.arg("-y").args(self.before()).args(["-f", "lavfi", "-i", &format!("testsrc2=s={}x{}:r={}", size.0, size.1, size.2)]);
        c.args(["-vf", &format!("format=yuv420p{}", self.filter())]).args(HD_COLOURS).args(self.args(20, size)).args(["-frames:v", "4"]).arg(&out);
        let ok = media::output_within(c, std::time::Duration::from_secs(12)).is_ok_and(|o| o.status.success());
        ok && {
            let mut c = media::ffmpeg();
            c.arg("-i").arg(&out).args(["-f", "null", "-"]);
            pictures(&out).is_some_and(|n| n == 4) && media::output_within(c, std::time::Duration::from_secs(12)).is_ok_and(|o| o.status.success() && o.stderr.is_empty())
        }
    }
}

/// How many pictures a video holds.
pub(super) fn pictures(f: &std::path::Path) -> Option<u64> {
    let mut c = media::ffprobe();
    c.args(["-v", "error", "-select_streams", "v:0", "-show_entries", "stream=nb_frames", "-of", "csv=p=0"]).arg(f);
    String::from_utf8_lossy(&crate::system::run(c).ok()?.stdout).trim().trim_end_matches(',').parse().ok()
}

/// The encoders that this ffmpeg has.
fn listed() -> &'static str {
    static L: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    L.get_or_init(|| {
        let mut c = crate::proc::command("ffmpeg");
        c.args(["-hide_banner", "-encoders"]);
        media::output_within(c, std::time::Duration::from_secs(10)).map(|o| String::from_utf8_lossy(&o.stdout).to_string()).unwrap_or_default()
    })
}

/// Those that let an export down: not again until CamTux is started anew.
static BAD: Mutex<Vec<Engine>> = Mutex::new(vec![]);

pub(super) fn give_up_on(e: &Engine) {
    BAD.lock().unwrap_or_else(|e| e.into_inner()).push(e.clone());
}

/// The graphics card's encoder for a video of this size, if there is one
/// that works. (It is tried out, which takes a moment the first time.)
pub fn hardware(size: (u32, u32, u32)) -> Option<Engine> {
    type Tried = std::collections::HashMap<(u32, u32, u32), Option<Engine>>;
    static TRIED: Mutex<Option<Tried>> = Mutex::new(None);
    if size.0 > WIDEST || size.1 > WIDEST {
        return None;
    }
    let bad = |e: &Engine| BAD.lock().unwrap_or_else(|e| e.into_inner()).contains(e);
    let mut t = TRIED.lock().unwrap_or_else(|e| e.into_inner());
    let t = t.get_or_insert_default();
    if let Some(e) = t.get(&size)
        && !e.as_ref().is_some_and(bad)
    {
        return e.clone();
    }
    let from = std::time::Instant::now();
    let e = Engine::all().into_iter().find(|e| !bad(e) && listed().contains(e.encoder()) && e.works(size));
    crate::log::note(format!("graphics card's encoder for {}×{}: {} ({:.1} s)", size.0, size.1, e.as_ref().map_or("none", |e| e.name()), from.elapsed().as_secs_f64()));
    t.insert(size, e.clone());
    e
}

/// What comes before the input, after the last filter, and as the encoder, and
/// what it is called.
pub type ForScreen = (Vec<String>, String, Vec<String>, &'static str);

/// The graphics card for a screen that is being recorded.
pub fn card_for_screen(size: (u32, u32, u32)) -> Option<ForScreen> {
    let e = hardware(size)?;
    Some((e.before(), e.filter().to_string(), e.keeping_up(size), e.name()))
}

/// The same for pictures that lie on a graphics card already (as Direct3D has
/// them) and stay there until they are encoded: every way there is with a card
/// of this maker, the most promising first. `true`: ffmpeg doesn't let us say
/// which colours it makes, so they have to be looked at.
/// (NVIDIA's encoder would also take them, but its driver decides what the
/// colours become.)
#[cfg(any(windows, test))]
pub fn card_for_its_own(maker: u32, size: (u32, u32, u32)) -> Vec<(ForScreen, bool)> {
    // Intel's encoder has a circuit of its own (`low_power`), which leaves the
    // rest of the chip to the desktop, and a way that uses that rest.
    const INTEL: &str = "hwmap=derive_device=qsv,format=qsv,vpp_qsv=format=nv12:out_color_matrix=bt709:out_range=limited";
    const INTEL_BY_D3D: &str = "scale_d3d11=format=nv12,hwmap=derive_device=qsv,format=qsv";
    const AMD: &str = "vpp_amf=format=nv12:color_profile=bt709:color_range=studio";
    const AMD_BY_D3D: &str = "scale_d3d11=format=nv12";
    const CIRCUIT: &[&str] = &["-low_power", "1"];
    const ALL: &[&str] = &["-low_power", "0"];
    type Row = (&'static str, &'static [&'static str], &'static str, bool);
    let (e, ways): (Engine, &[Row]) = match maker {
        0x8086 => (Engine::Qsv, &[(INTEL, CIRCUIT, "Intel Quick Sync (own circuit)", false), (INTEL, ALL, "Intel Quick Sync", false), (INTEL_BY_D3D, CIRCUIT, "Intel Quick Sync (own circuit, Direct3D's colours)", true)]),
        0x1002 => (Engine::Amf, &[(AMD, &[], "AMD AMF", false), (AMD_BY_D3D, &[], "AMD AMF (Direct3D's colours)", true)]),
        _ => return vec![],
    };
    if size.0 > WIDEST || size.1 > WIDEST || !listed().contains(e.encoder()) {
        return vec![];
    }
    ways.iter()
        .map(|(filter, more, name, unsure)| {
            let args = [e.keeping_up(size), more.iter().map(|s| s.to_string()).collect()].concat();
            ((vec![], filter.to_string(), args, *name), *unsure)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Whatever encoder this computer has makes a video that is as it should
    /// be; and one that lets it down is replaced by the processor's.
    #[test]
    fn a_graphics_card_that_fails_is_replaced() {
        if !crate::media::tool_available("ffmpeg") {
            return;
        }
        let d = std::env::temp_dir().join(format!("camtux-engine-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let mut p = Project { width: 640, height: 360, fps: 30, background: [200, 30, 30, 255], ..Default::default() };
        let c = p.make_clip(ClipContent::Text(TextAnn { text: "Hello".into(), ..Default::default() }), 0.0, 1.0);
        p.tracks[0].clips.push(c);
        let make = |job: ExportJob| {
            let out = d.join("x.mp4");
            export_to(&p, &out, ExportKind::Mp4 { crf: 20 }, None, 1.0, None, &job).unwrap();
            let (_, _, px) = media::grab_frame(&out, 0.5, 64, 36).unwrap();
            assert!((px[0] as i32 - 200).abs() < 8 && (px[1] as i32 - 30).abs() < 8 && (px[2] as i32 - 30).abs() < 8, "{:?}", &px[..4]);
            assert_eq!(pictures(&out), Some(30));
            job.made_by.lock().unwrap().clone()
        };
        let real = hardware((640, 360, 30));
        eprintln!("ENGINE here: {real:?}");
        let job = ExportJob { engines: Engines::Auto, ..ExportJob::new(d.join("x.mp4")) };
        assert_eq!(make(job), real.map(|e| e.name()).unwrap_or("x264"));
        // a card that isn't there, and one that isn't even an encoder
        for bad in [Engine::Vaapi("/dev/dri/none".into(), false), Engine::Amf] {
            if bad == Engine::Amf && cfg!(windows) {
                continue;
            }
            assert!(!bad.works((640, 360, 30)));
            let job = ExportJob { force: Some(bad), ..ExportJob::new(d.join("x.mp4")) };
            assert_eq!(make(job), "x264");
        }
        assert_eq!(hardware((8000, 4000, 30)), None);
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn quality_means_the_same_everywhere() {
        let s = (1920, 1080, 30);
        let of = |e: Engine, crf| e.args(crf, s).join(" ");
        assert!(of(Engine::X264, 20).contains("-crf 20"));
        assert!(of(Engine::Nvenc, 20).contains("-cq 20"));
        assert!(of(Engine::VideoToolbox(true), 20).contains("-q:v 65"));
        assert!(of(Engine::VideoToolbox(true), 32).contains("-q:v 35"));
        assert!(of(Engine::VideoToolbox(false), 20).contains("-b:v 11819k"));
        assert!(of(Engine::VideoToolbox(false), 26).contains("-b:v 5909k"));
        assert!(of(Engine::Vaapi("/dev/dri/renderD128".into(), true), 18).ends_with("-low_power 1"));
    }
}
