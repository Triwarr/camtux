//! Colour tools: .cube 3D LUTs and frame statistics for the scopes.

use std::path::Path;

/// A 3D lookup table in the (open, widely used) .cube text format.
pub struct Cube {
    pub size: usize,
    min: [f32; 3],
    max: [f32; 3],
    /// RGB triples, red varying fastest.
    data: Vec<[f32; 3]>,
}

impl Cube {
    pub fn load(path: &Path) -> anyhow::Result<Cube> {
        let meta = std::fs::metadata(path)?;
        if !meta.is_file() || meta.len() > 64 * 1024 * 1024 {
            anyhow::bail!("not a .cube file (must be a regular file under 64 MB)");
        }
        Self::parse(&std::fs::read_to_string(path)?)
    }

    pub fn parse(s: &str) -> anyhow::Result<Cube> {
        let mut size = 0usize;
        let mut min = [0.0f32; 3];
        let mut max = [1.0f32; 3];
        let mut data = Vec::new();
        let nums = |l: &str| -> Vec<f32> { l.split_whitespace().filter_map(|x| x.parse().ok()).collect() };
        for line in s.lines() {
            let l = line.trim();
            if l.is_empty() || l.starts_with('#') || l.starts_with("TITLE") {
                continue;
            }
            if let Some(r) = l.strip_prefix("LUT_3D_SIZE") {
                size = r.trim().parse()?;
                if !(2..=256).contains(&size) {
                    anyhow::bail!("unsupported LUT size {size} (2-256)");
                }
            } else if l.starts_with("LUT_1D_SIZE") {
                anyhow::bail!("1D LUTs are not supported, only 3D .cube files");
            } else if let Some(r) = l.strip_prefix("DOMAIN_MIN") {
                let v = nums(r);
                if v.len() == 3 {
                    min = [v[0], v[1], v[2]];
                }
            } else if let Some(r) = l.strip_prefix("DOMAIN_MAX") {
                let v = nums(r);
                if v.len() == 3 {
                    max = [v[0], v[1], v[2]];
                }
            } else if l.chars().next().map(|c| c.is_ascii_digit() || c == '-' || c == '.').unwrap_or(false) {
                let v = nums(l);
                if v.len() == 3 {
                    data.push([v[0], v[1], v[2]]);
                }
            }
        }
        let expected = size.checked_pow(3).unwrap_or(usize::MAX);
        if size < 2 || data.len() != expected {
            anyhow::bail!("not a valid 3D .cube file (size {size}, {} entries)", data.len());
        }
        Ok(Cube { size, min, max, data })
    }

    /// Map an RGB colour (0..1) through the LUT with trilinear interpolation.
    /// (a million times for each picture that plays: no detours)
    #[inline]
    pub fn apply(&self, c: [f32; 3]) -> [f32; 3] {
        let n = (self.size - 1) as f32;
        let mut idx = [0usize; 3];
        let mut frac = [0f32; 3];
        for i in 0..3 {
            let v = ((c[i] - self.min[i]) / (self.max[i] - self.min[i]).max(1e-6)).clamp(0.0, 1.0) * n;
            let f = (v as usize).min(self.size - 2);
            idx[i] = f;
            frac[i] = v - f as f32;
        }
        let (dg, db) = (self.size, self.size * self.size);
        let o = idx[0] + idx[1] * dg + idx[2] * db;
        let [fr, fg, fb] = frac;
        let near = &self.data[o..o + dg + 2];
        let far = &self.data[o + db..o + db + dg + 2];
        let mut out = [0f32; 3];
        for (k, out) in out.iter_mut().enumerate() {
            let side = |d: &[[f32; 3]]| {
                let a = d[0][k] + (d[1][k] - d[0][k]) * fr;
                let b = d[dg][k] + (d[dg + 1][k] - d[dg][k]) * fr;
                a + (b - a) * fg
            };
            let (a, b) = (side(near), side(far));
            *out = a + (b - a) * fb;
        }
        out
    }
}

/// Scope data from an RGBA frame: a luma waveform (256 rows x `cols`
/// columns of hit counts) and per-channel histograms.
pub struct Scopes {
    pub waveform: Vec<u32>,
    pub hist: [[u32; 256]; 3],
}

pub fn scopes(rgba: &[u8], w: usize, h: usize, cols: usize) -> Scopes {
    let mut s = Scopes { waveform: vec![0; 256 * cols], hist: [[0; 256]; 3] };
    if w == 0 || h == 0 {
        return s;
    }
    let step = ((w * h) / 200_000).max(1);
    let mut i = 0;
    while i < w * h {
        let p = &rgba[i * 4..i * 4 + 4];
        let x = i % w;
        let y = (0.2126 * p[0] as f32 + 0.7152 * p[1] as f32 + 0.0722 * p[2] as f32) as usize;
        let col = x * cols / w;
        s.waveform[(255 - y.min(255)) * cols + col] += 1;
        for (h, v) in s.hist.iter_mut().zip(p) {
            h[*v as usize] += 1;
        }
        i += step;
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn hostile_cube_sizes() {
        assert!(Cube::parse("LUT_3D_SIZE 4194304\n0 0 0\n0 0 0\n0 0 0\n0 0 0\n").is_err());
        assert!(Cube::parse("LUT_3D_SIZE 1\n0 0 0\n").is_err());
    }

    #[test]
    fn identity_and_invert_cube() {
        let mut txt = String::from("TITLE \"t\"\nLUT_3D_SIZE 2\n");
        for b in 0..2 {
            for g in 0..2 {
                for r in 0..2 {
                    txt.push_str(&format!("{} {} {}\n", 1 - r, 1 - g, 1 - b));
                }
            }
        }
        let c = Cube::parse(&txt).unwrap();
        let o = c.apply([0.25, 0.5, 1.0]);
        assert!((o[0] - 0.75).abs() < 1e-5 && (o[1] - 0.5).abs() < 1e-5 && o[2].abs() < 1e-5);
    }
}
