//! `.cube` colour tables.
use anyhow::{Context as _, Result, bail, ensure};
use std::io::Read as _;
use std::path::Path;

/// A 3D table from a `.cube` file, red changing fastest.
pub struct Lut {
    size: usize,
    table: Vec<[f32; 3]>,
    /// Input range of each channel.
    min: [f32; 3],
    max: [f32; 3],
}

/// 65 points a side, the largest in common use, is about 7 MB of text.
const LUT_BYTES: u64 = 16 << 20;
const LUT_SIZE: usize = 65;

impl Lut {
    pub fn parse(text: &str) -> Result<Self> {
        let (mut size, mut min, mut max) = (0, [0.0f32; 3], [1.0f32; 3]);
        let mut table = Vec::new();
        let numbers = |words: &mut std::str::SplitWhitespace| -> Result<Vec<f32>> {
            words
                .map(|w| {
                    let v: f32 = w.parse().context("not a number")?;
                    ensure!(v.is_finite() && v.abs() <= 1e4, "number out of range");
                    Ok(v)
                })
                .collect()
        };
        let triple = |v: Vec<f32>| <[f32; 3]>::try_from(v).ok().context("three numbers expected");
        for line in text.lines().map(str::trim) {
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let mut words = line.split_whitespace();
            match words.clone().next().unwrap_or_default() {
                "TITLE" => {}
                "LUT_3D_SIZE" => {
                    size = words.nth(1).context("no size")?.parse().context("bad size")?;
                    ensure!((2..=LUT_SIZE).contains(&size), "unsupported table size {size}");
                }
                "DOMAIN_MIN" => {
                    words.next();
                    min = triple(numbers(&mut words)?)?;
                }
                "DOMAIN_MAX" => {
                    words.next();
                    max = triple(numbers(&mut words)?)?;
                }
                "LUT_3D_INPUT_RANGE" => {
                    words.next();
                    let [low, high] = numbers(&mut words)?[..] else {
                        bail!("two numbers expected");
                    };
                    (min, max) = ([low; 3], [high; 3]);
                }
                _ => {
                    ensure!(size > 0 && table.len() < size * size * size, "not a 3D .cube file");
                    table.push(triple(numbers(&mut words)?)?);
                }
            }
        }
        ensure!(size > 0 && table.len() == size * size * size, "the table is incomplete");
        ensure!((0..3).all(|i| max[i] > min[i]), "bad input range");
        Ok(Self { size, table, min, max })
    }

    pub fn load(path: &Path) -> Result<Self> {
        let file = std::fs::File::open(path)?;
        ensure!(file.metadata()?.is_file(), "not a file");
        let mut bytes = Vec::new();
        file.take(LUT_BYTES + 1).read_to_end(&mut bytes)?;
        if bytes.len() as u64 > LUT_BYTES {
            bail!("larger than {} MB", LUT_BYTES >> 20);
        }
        // Only the title and comments may hold other than ASCII, in whatever encoding, and they are not used.
        Self::parse(String::from_utf8_lossy(&bytes).trim_start_matches('\u{feff}'))
    }

    /// Trilinear interpolation.
    #[inline]
    pub(super) fn map(&self, rgb: [f32; 3]) -> [f32; 3] {
        let n = self.size;
        let mut low = [0; 3];
        let mut f = [0.0; 3];
        for i in 0..3 {
            let x = ((rgb[i] - self.min[i]) / (self.max[i] - self.min[i])).clamp(0.0, 1.0) * (n - 1) as f32;
            low[i] = (x as usize).min(n - 2);
            f[i] = x - low[i] as f32;
        }
        let at = low[0] + low[1] * n + low[2] * n * n;
        let mix = |a: [f32; 3], b: [f32; 3], t: f32| std::array::from_fn(|i| a[i] + (b[i] - a[i]) * t);
        let line = |at: usize| mix(self.table[at], self.table[at + 1], f[0]);
        let face = |at: usize| mix(line(at), line(at + n), f[1]);
        mix(face(at), face(at + n * n), f[2])
    }
}
