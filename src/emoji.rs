//! Emoji: the full Unicode set from Microsoft's Fluent Emoji ("modern"
//! colour style, MIT licence), downloaded on demand into the user's data
//! folder and drawn as vectors with resvg. CamTux ships no emoji artwork of
//! its own; names and groups come from the `emojis` crate.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

/// npm package with the Fluent Emoji SVGs, pinned and checksummed.
pub const PACK_URL: &str = "https://registry.npmjs.org/fluentui-emoji/-/fluentui-emoji-1.3.0.tgz";
pub const PACK_SHA256: &str = "ec892e607e854859b812c7d827801756adc19955b0ef56d4ae8afcddd19492c5";
pub const PACK_CREDIT: &str = "Emoji: Fluent Emoji by Microsoft (MIT licence)";

pub const TONES: [(&str, [u8; 3]); 6] = [
    ("default", [255, 200, 60]),
    ("light", [247, 222, 198]),
    ("medium-light", [228, 190, 150]),
    ("medium", [196, 148, 104]),
    ("medium-dark", [150, 104, 70]),
    ("dark", [96, 66, 48]),
];

pub fn pack_dir() -> PathBuf {
    dirs::data_dir().unwrap_or_else(std::env::temp_dir).join("camtux").join("emoji").join("fluent-modern")
}

pub fn installed() -> bool {
    static C: crate::extras::Cached<bool> = crate::extras::Cached::new(look_installed);
    C.get()
}

fn look_installed() -> bool {
    std::fs::read_dir(pack_dir()).map(|d| d.flatten().take(200).count() >= 200).unwrap_or(false)
}

/// Safe file name for an emoji (letters, digits and dashes only).
pub fn safe_slug(s: &str) -> bool {
    !s.is_empty() && s.len() < 120 && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
}

pub fn svg_path(slug: &str) -> Option<PathBuf> {
    safe_slug(slug).then(|| pack_dir().join(format!("{slug}.svg")))
}

/// Download and unpack the emoji pack (blocking; run it in the background).
pub fn download() -> Result<PathBuf, String> {
    let dir = pack_dir();
    let parent = dir.parent().ok_or("no data folder")?.to_path_buf();
    std::fs::create_dir_all(&parent).map_err(|e| e.to_string())?;
    let tgz = parent.join("fluentui-emoji.tgz.part");
    let st = crate::proc::command("curl")
        .args(["-L", "--fail", "--silent", "--show-error", "--proto", "=https", "-o"])
        .arg(&tgz)
        .arg(PACK_URL)
        .status()
        .map_err(|e| format!("curl: {e}"))?;
    if !st.success() {
        let _ = std::fs::remove_file(&tgz);
        return Err("Could not download the emoji pack.".into());
    }
    if crate::proc::sha256_file(&tgz).as_deref() != Some(PACK_SHA256) {
        let _ = std::fs::remove_file(&tgz);
        return Err("The emoji pack's checksum didn't match; not installed.".into());
    }
    let tmp = parent.join("fluent-modern.part");
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).map_err(|e| e.to_string())?;
    // (Windows 10+ ships tar and curl too)
    let mut tar = crate::proc::command("tar");
    tar.args(["xzf"]).arg(&tgz).arg("--strip-components=3");
    #[cfg(not(windows))]
    tar.args(["--no-same-owner", "--no-same-permissions"]);
    let st = tar
        .arg("-C")
        .arg(&tmp)
        .arg("package/icons/modern")
        .status()
        .map_err(|e| format!("tar: {e}"))?;
    let _ = std::fs::remove_file(&tgz);
    if !st.success() {
        let _ = std::fs::remove_dir_all(&tmp);
        return Err("Could not unpack the emoji pack.".into());
    }
    // keep only plain .svg files with safe names
    if let Ok(rd) = std::fs::read_dir(&tmp) {
        for e in rd.flatten() {
            let n = e.file_name().to_string_lossy().to_string();
            let ok = n.strip_suffix(".svg").is_some_and(safe_slug) && e.file_type().map(|t| t.is_file()).unwrap_or(false);
            if !ok {
                let _ = std::fs::remove_file(e.path());
                let _ = std::fs::remove_dir_all(e.path());
            }
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::rename(&tmp, &dir).map_err(|e| e.to_string())?;
    Ok(dir)
}

#[derive(Clone, Debug)]
pub struct Entry {
    /// File name without .svg (for tone variants: the default tone).
    pub slug: String,
    pub name: String,
    pub group: &'static str,
    pub chars: String,
    /// Has light…dark variants named `<base>-<tone>`.
    pub tone_base: Option<String>,
}

impl Entry {
    pub fn slug_for(&self, tone: usize) -> String {
        match &self.tone_base {
            Some(b) => format!("{b}-{}", TONES[tone.min(5)].0),
            None => self.slug.clone(),
        }
    }
}

pub const GROUPS: [&str; 10] = [
    "Smileys & emotion",
    "People & body",
    "Animals & nature",
    "Food & drink",
    "Travel & places",
    "Activities",
    "Objects",
    "Symbols",
    "Flags",
    "Other",
];

fn group_name(g: emojis::Group) -> &'static str {
    use emojis::Group as G;
    match g {
        G::SmileysAndEmotion => GROUPS[0],
        G::PeopleAndBody => GROUPS[1],
        G::AnimalsAndNature => GROUPS[2],
        G::FoodAndDrink => GROUPS[3],
        G::TravelAndPlaces => GROUPS[4],
        G::Activities => GROUPS[5],
        G::Objects => GROUPS[6],
        G::Symbols => GROUPS[7],
        G::Flags => GROUPS[8],
    }
}

fn slugify(name: &str) -> String {
    let mut s = String::new();
    let mut dash = false;
    for c in name.chars() {
        let c = match c {
            'é' | 'è' | 'ê' => 'e',
            'ñ' => 'n',
            'ô' | 'ó' => 'o',
            'í' => 'i',
            'ã' | 'å' => 'a',
            c => c,
        };
        if c.is_ascii_alphanumeric() {
            s.push(c.to_ascii_lowercase());
            dash = false;
        } else if !dash && !s.is_empty() {
            s.push('-');
            dash = true;
        }
    }
    s.trim_end_matches('-').to_string()
}

/// The pack's picture for an emoji as typed ("👍🏽"), if it has one.
pub fn slug_of(s: &str) -> Option<String> {
    use emojis::SkinTone as T;
    use std::sync::{Mutex, OnceLock};
    static KNOWN: OnceLock<Mutex<HashMap<String, Option<String>>>> = OnceLock::new();
    let mut known = KNOWN.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner());
    if let Some(k) = known.get(s) {
        return k.clone();
    }
    let slug = emojis::get(s).and_then(|e| {
        let tone = match e.skin_tone() {
            Some(T::Light) => 1,
            Some(T::MediumLight) => 2,
            Some(T::Medium) => 3,
            Some(T::MediumDark) => 4,
            Some(T::Dark) => 5,
            _ => 0,
        };
        let plain = if tone > 0 { e.with_skin_tone(T::Default).unwrap_or(e) } else { e };
        let base = slugify(plain.name());
        [format!("{base}-{}", TONES[tone].0), base].into_iter().find(|f| svg_path(f).is_some_and(|p| p.is_file()))
    });
    if known.len() > 5000 {
        known.clear();
    }
    known.insert(s.to_string(), slug.clone());
    slug
}

/// Every emoji the installed pack has, in Unicode order, with names and
/// groups. Files the metadata doesn't know go to "Other".
pub fn index() -> Vec<Entry> {
    let Ok(rd) = std::fs::read_dir(pack_dir()) else { return vec![] };
    let files: HashSet<String> = rd.flatten().filter_map(|e| e.file_name().to_string_lossy().strip_suffix(".svg").map(String::from)).collect();
    let mut used: HashSet<String> = HashSet::new();
    let mut out = vec![];
    for e in emojis::iter() {
        let slug = slugify(e.name());
        let (file, tone_base) = if files.contains(&slug) {
            (slug.clone(), None)
        } else if files.contains(&format!("{slug}-default")) {
            (format!("{slug}-default"), Some(slug.clone()))
        } else {
            continue;
        };
        if let Some(b) = &tone_base {
            for (t, _) in TONES {
                used.insert(format!("{b}-{t}"));
            }
        }
        used.insert(file.clone());
        out.push(Entry { slug: file, name: e.name().to_string(), group: group_name(e.group()), chars: e.as_str().to_string(), tone_base });
    }
    let mut rest: Vec<&String> = files.iter().filter(|f| !used.contains(*f)).collect();
    rest.sort();
    // tone families the metadata missed
    let mut seen_base: HashMap<String, ()> = HashMap::new();
    for f in rest {
        let base = TONES.iter().find_map(|(t, _)| f.strip_suffix(&format!("-{t}")).map(String::from));
        if let Some(b) = base {
            if seen_base.insert(b.clone(), ()).is_some() {
                continue;
            }
            let has_default = files.contains(&format!("{b}-default"));
            out.push(Entry {
                slug: if has_default { format!("{b}-default") } else { f.clone() },
                name: b.replace('-', " "),
                group: GROUPS[9],
                chars: String::new(),
                tone_base: has_default.then_some(b),
            });
        } else {
            out.push(Entry { slug: f.clone(), name: f.replace('-', " "), group: GROUPS[9], chars: String::new(), tone_base: None });
        }
    }
    out
}

/// Rasterise an emoji to a `px`-sized square pixmap (premultiplied RGBA).
pub fn rasterize(slug: &str, px: u32) -> Option<tiny_skia::Pixmap> {
    let path = svg_path(slug)?;
    let data = std::fs::read(&path).ok()?;
    if data.len() > 4 << 20 {
        return None;
    }
    let tree = resvg::usvg::Tree::from_data(&data, &resvg::usvg::Options::default()).ok()?;
    let px = px.clamp(8, 2048);
    let size = tree.size();
    let s = px as f32 / size.width().max(size.height()).max(1.0);
    let mut pm = resvg::tiny_skia::Pixmap::new(px, px)?;
    let (ox, oy) = ((px as f32 - size.width() * s) / 2.0, (px as f32 - size.height() * s) / 2.0);
    resvg::render(&tree, resvg::tiny_skia::Transform::from_row(s, 0.0, 0.0, s, ox, oy), &mut pm.as_mut());
    let out = tiny_skia::Pixmap::from_vec(pm.take(), tiny_skia::IntSize::from_wh(px, px)?)?;
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// CAMTUX_EMOJI_TEST=1: download the real pack and check it end to end.
    #[test]
    fn pack_end_to_end() {
        if std::env::var_os("CAMTUX_EMOJI_TEST").is_none() {
            return;
        }
        download().expect("download");
        assert!(installed());
        let ix = index();
        eprintln!("emoji: {} entries, {} with skin tones, {} other", ix.len(), ix.iter().filter(|e| e.tone_base.is_some()).count(), ix.iter().filter(|e| e.group == "Other").count());
        assert!(ix.len() > 1300);
        let thumbs = ix.iter().find(|e| e.name == "thumbs up").expect("thumbs up");
        for t in 0..6 {
            assert!(svg_path(&thumbs.slug_for(t)).unwrap().exists(), "{}", thumbs.slug_for(t));
        }
        let pm = rasterize("grinning-face", 128).expect("render");
        let opaque = pm.data().as_chunks::<4>().0.iter().filter(|p| p[3] > 200).count();
        assert!(opaque > 128 * 128 / 3, "grinning face mostly empty");
        // every group has something
        for g in &GROUPS[..9] {
            assert!(ix.iter().any(|e| e.group == *g), "{g} empty");
        }
    }

    #[test]
    fn slugs() {
        assert_eq!(slugify("grinning face"), "grinning-face");
        assert_eq!(slugify("face with tears of joy"), "face-with-tears-of-joy");
        assert_eq!(slugify("1st place medal"), "1st-place-medal");
        assert_eq!(slugify("piñata"), "pinata");
        assert!(safe_slug("thumbs-up-medium-dark"));
        assert!(!safe_slug("../etc/passwd"));
        assert!(!safe_slug("a/b"));
    }
}
