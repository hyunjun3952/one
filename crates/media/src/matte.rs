//! Background removal. A portrait matting model (MODNet) finds the person in every source frame of a clip
//! once; the opacity is saved per frame, and preview and export read it back as the frame's alpha.
use crate::compose::{byte, each_pixel, to_rgb, turned};
use crate::{Cursor, Frame};
use anyhow::{Context as _, Result, bail, ensure};
use one_core::{Matte, Project, SECOND, Time};
use std::collections::{BTreeMap, HashMap};
use std::fs::File;
use std::io::{Read as _, Write as _};
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};
use tract_onnx::prelude::*;

/// MODNet, Apache 2.0, as converted to ONNX for transformers.js: 26 MB.
pub const MATTE_MODEL_URL: &str =
    "https://huggingface.co/Xenova/modnet/resolve/fa2fa546052fba4c08921230a26cc69a333fca12/onnx/model.onnx";
pub const MATTE_MODEL_SHA256: &str = "07c308cf0fc7e6e8b2065a12ed7fc07e1de8febb7dc7839d7b7f15dd66584df9";

/// Works out a matte: RGB in -1 .. 1, one plane per colour, of the given width and height; opacity 0 .. 1.
pub type Infer<'a> = dyn Fn(&[f32], (usize, usize)) -> Result<Vec<f32>> + Sync + 'a;

type Plan = TypedRunnableModel;
type Ready = ((usize, usize), Result<Arc<Plan>, String>);

/// The model, made ready for one picture size at its first use.
pub struct Modnet {
    graph: InferenceModel,
    plan: OnceLock<Ready>,
}

impl Modnet {
    pub fn load(path: &Path) -> Result<Self> {
        let graph = tract_onnx::onnx()
            .model_for_path(path)
            .map_err(|e| anyhow::anyhow!("{e:#}"))
            .context("배경 제거 모델을 읽을 수 없습니다")?;
        Ok(Self {
            graph,
            plan: OnceLock::new(),
        })
    }

    pub fn run(&self, input: &[f32], (w, h): (usize, usize)) -> Result<Vec<f32>> {
        let (size, plan) = self.plan.get_or_init(|| {
            let plan = (|| {
                let fact = f32::fact([1, 3, h, w]).into();
                self.graph
                    .clone()
                    .with_input_fact(0, fact)?
                    .into_optimized()?
                    .into_runnable()
            })();
            ((w, h), plan.map_err(|e| format!("{e:#}")))
        });
        ensure!(*size == (w, h), "picture size changed during the analysis");
        let plan = plan.clone().map_err(anyhow::Error::msg)?;
        let tensor = Tensor::from_shape(&[1, 3, h, w], input).map_err(|e| anyhow::anyhow!("{e:#}"))?;
        let out = plan.run(tvec!(tensor.into())).map_err(|e| anyhow::anyhow!("{e:#}"))?;
        let view = out[0]
            .to_plain_array_view::<f32>()
            .map_err(|e| anyhow::anyhow!("{e:#}"))?;
        Ok(view.iter().copied().collect())
    }
}

/// The model's picture size for a frame: upright, 512 on the long side, both sides a multiple of 32.
fn model_size(frame: &Frame) -> (usize, usize) {
    let (w, h) = (frame.nv12.width() as f64, frame.nv12.height() as f64);
    let (uw, uh) = if frame.turn % 2 == 1 { (h, w) } else { (w, h) };
    let side = |v: f64| ((v / 32.0).round() as usize).max(1) * 32;
    if uw >= uh {
        (512, side(512.0 * uh / uw))
    } else {
        (side(512.0 * uw / uh), 512)
    }
}

/// The upright picture at the model's size, in -1 .. 1, red plane first. Four samples per pixel.
fn input(frame: &Frame, (mw, mh): (usize, usize)) -> Vec<f32> {
    let f = &frame.nv12;
    let (w, h) = (f.width() as usize, f.height() as usize);
    let (luma, chroma, ls, cs) = (f.data(0), f.data(1), f.stride(0), f.stride(1));
    let plane = mw * mh;
    let mut out = vec![0.0; 3 * plane];
    for j in 0..mh {
        for i in 0..mw {
            let mut sum = [0.0f32; 3];
            for (dx, dy) in [(0.25, 0.25), (0.75, 0.25), (0.25, 0.75), (0.75, 0.75)] {
                let upright = [(i as f32 + dx) / mw as f32, (j as f32 + dy) / mh as f32];
                let [u, v] = turned(upright, frame.turn);
                let x = ((u * w as f32) as usize).min(w - 1);
                let y = ((v * h as f32) as usize).min(h - 1);
                let at = y / 2 * cs + x / 2 * 2;
                let yuv = [luma[y * ls + x] as f32, chroma[at] as f32, chroma[at + 1] as f32];
                let rgb = to_rgb(yuv, frame.colour);
                for c in 0..3 {
                    sum[c] += rgb[c].clamp(0.0, 1.0);
                }
            }
            for c in 0..3 {
                out[c * plane + j * mw + i] = sum[c] / 2.0 - 1.0;
            }
        }
    }
    out
}

const SIZE: &str = "size";

/// Mattes found and written to a file of their own, not yet part of the project. [`Found::settle`] makes them so;
/// dropped without that (cancelled after the last check, the project left, the file changed meanwhile), the new
/// file is deleted and the earlier one was never touched.
pub struct Found {
    /// None once settled.
    matte: Option<Matte>,
    /// The earlier analysis's file, which the new one holds all of and takes the place of.
    earlier: Option<PathBuf>,
}

impl Found {
    /// For mattes already in `matte.path`, to go in place of `earlier` when settled.
    pub fn new(matte: Matte, earlier: Option<PathBuf>) -> Self {
        Self {
            matte: Some(matte),
            earlier,
        }
    }

    /// The mattes, in the earlier file's place: undo and older versions of the project find what they had under
    /// the same name. A program holding the earlier file may not let it be replaced, and then both stay.
    pub fn settle(mut self) -> Matte {
        let matte = self.matte.take().expect("settled once");
        match self.earlier.take() {
            Some(earlier) if std::fs::rename(&matte.path, &earlier).is_ok() => Matte { path: earlier, ..matte },
            _ => matte,
        }
    }
}

impl Drop for Found {
    fn drop(&mut self) {
        if let Some(matte) = self.matte.take() {
            let _ = std::fs::remove_file(matte.path);
        }
    }
}

/// Finds the person in every source frame `clip` shows and saves the mattes in a new file in `dir`, with
/// those of the file's earlier analysis, whose frames are not worked out again. None when cancelled. Nothing
/// that was there is changed until the result is settled.
pub fn find_person(
    project: &Project,
    clip: u32,
    dir: &Path,
    infer: &Infer,
    progress: &mut dyn FnMut(f32) -> bool,
) -> Result<Option<Found>> {
    let c = project.clip(clip).context("no such clip")?;
    let media = project.media(c.media).context("clip without media")?;
    if media.generated.is_some() || media.is_still() {
        bail!("영상 파일의 클립만 배경을 지울 수 있습니다");
    }
    let range = (c.source_in, c.source_in + c.source_len());
    // An earlier analysis whose file is gone is started over.
    let old = media
        .matte
        .as_ref()
        .and_then(|m| Some((m, zip::ZipArchive::new(File::open(&m.path).ok()?).ok()?)));
    let mut cursor = Cursor::open(&media.path)?;
    let first = cursor.frame_at(range.0)?;
    let size = model_size(&first);
    let step = media
        .video
        .as_ref()
        .map_or(SECOND / 30, |v| v.rate.frame_time(1).max(1));
    let expected = ((range.1 - range.0) / step + 1) as f32;
    std::fs::create_dir_all(dir)?;
    let stem = media.path.file_stem().map_or("matte".into(), |s| s.to_string_lossy());
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let fresh = dir.join(format!("{stem}-{nanos}.zip"));
    // The new file holds all of the earlier one, so it takes its place once settled.
    let out = old
        .as_ref()
        .map(|(m, _)| m.path.clone())
        .filter(|path| path.parent() == Some(dir));
    let part = one_core::part_path(&fresh);
    let written = (|| {
        let mut zip = zip::ZipWriter::new(File::create(&part)?);
        let options = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
        zip.start_file(SIZE, options)?;
        zip.write_all(format!("{} {}", size.0, size.1).as_bytes())?;
        let mut old = old.map(|(_, a)| a);
        let threads = std::thread::available_parallelism().map_or(1, |n| n.get());
        let (mut next, mut done) = (Some(first), 0usize);
        while next.is_some() {
            // A batch of frames, one per core, that the earlier analysis has not done.
            let mut batch = Vec::new();
            while batch.len() < threads
                && let Some(frame) = next.take()
            {
                next = cursor.advance()?.filter(|f| f.pts < range.1);
                done += 1;
                let known = old
                    .as_mut()
                    .is_some_and(|a| a.index_for_name(&frame.pts.to_string()).is_some());
                if !known {
                    batch.push(frame);
                }
            }
            if !progress((done as f32 / expected).min(1.0)) {
                return Ok(false);
            }
            for (frame, matte) in batch.iter().zip(mattes(&batch, size, infer)) {
                let matte = matte?;
                ensure!(
                    matte.len() == size.0 * size.1,
                    "the model answered a picture of another size"
                );
                zip.start_file(frame.pts.to_string(), options)?;
                zip.write_all(&matte.iter().map(|&v| byte(v * 255.0)).collect::<Vec<u8>>())?;
            }
        }
        if let Some(mut old) = old {
            for i in 0..old.len() {
                let entry = old.by_index_raw(i)?;
                if entry.name()? != SIZE {
                    zip.raw_copy_file(entry)?;
                }
            }
        }
        zip.finish()?;
        Ok::<_, anyhow::Error>(true)
    })();
    match written {
        Ok(true) => {
            std::fs::rename(&part, &fresh)?;
            let before = media.matte.clone().filter(|m| m.path.is_file()).unwrap_or_default();
            let matte = Matte { path: fresh, ..before }.with(range);
            Ok(Some(Found::new(matte, out)))
        }
        other => {
            let _ = std::fs::remove_file(&part);
            other.map(|_| None)
        }
    }
}

/// What the model finds in each frame, all at once.
fn mattes(batch: &[Arc<Frame>], size: (usize, usize), infer: &Infer) -> Vec<Result<Vec<f32>>> {
    std::thread::scope(|s| {
        let jobs: Vec<_> = batch
            .iter()
            .map(|f| s.spawn(move || infer(&input(f, size), size)))
            .collect();
        jobs.into_iter().map(|j| j.join().expect("matting thread")).collect()
    })
}

/// The longest side a matte file may say its pictures have. The analysis writes 512 (`model_size`); the rest is
/// room, and a bound on what a damaged file can make this take.
const MATTE_SIDE: usize = 4096;

/// An open file of mattes: its picture size and where each frame time is.
struct Opened {
    archive: zip::ZipArchive<File>,
    size: (usize, usize),
    /// Bytes of one matte: the two sides multiplied.
    length: usize,
    times: BTreeMap<Time, usize>,
    /// Of the file as it was opened: a later analysis writes over it.
    stamp: Stamp,
}

type Stamp = Option<(u64, std::time::SystemTime)>;

fn stamp(path: &Path) -> Stamp {
    let data = std::fs::metadata(path).ok()?;
    Some((data.len(), data.modified().ok()?))
}

impl Opened {
    fn open(path: &Path) -> Result<Self> {
        let mut archive = zip::ZipArchive::new(File::open(path)?)?;
        let mut text = String::new();
        // Two numbers: a longer line is a damaged file, and is not unpacked further.
        archive.by_name(SIZE)?.take(65).read_to_string(&mut text)?;
        ensure!(text.len() <= 64, "damaged matte file: its size line is too long");
        let size: (usize, usize) = text
            .split_once(' ')
            .and_then(|(w, h)| Some((w.parse().ok()?, h.parse().ok()?)))
            .context("matte file without its size")?;
        ensure!(
            [size.0, size.1].iter().all(|side| (1..=MATTE_SIDE).contains(side)),
            "damaged matte file: size {}x{}",
            size.0,
            size.1
        );
        let length = size.0.checked_mul(size.1).context("damaged matte file")?;
        let times = (0..archive.len())
            .filter_map(|i| Some((archive.name_for_index(i)?.ok()?.parse().ok()?, i)))
            .collect();
        Ok(Self {
            archive,
            size,
            length,
            times,
            stamp: stamp(path),
        })
    }

    /// The matte of the frame at `t`. None when that frame was not analysed.
    fn at(&mut self, t: Time) -> Result<Option<Vec<u8>>> {
        // A proxy keeps the frame times, give or take rounding.
        let Some((&found, &i)) = self.times.range(..=t + SECOND / 1000).next_back() else {
            return Ok(None);
        };
        if t - found > SECOND / 20 {
            return Ok(None);
        }
        let mut bytes = Vec::with_capacity(self.length);
        // One byte past the length is enough to tell one that is too long: the rest is never unpacked.
        (self.archive.by_index(i)?)
            .take(self.length as u64 + 1)
            .read_to_end(&mut bytes)?;
        ensure!(bytes.len() == self.length, "damaged matte file");
        Ok(Some(bytes))
    }
}

/// The frame with its opacity multiplied by the matte, scaled up and turned to the decoded picture.
fn cut(frame: &Frame, matte: &[u8], (mw, mh): (usize, usize)) -> Frame {
    let (w, h) = (frame.nv12.width() as usize, frame.nv12.height() as usize);
    let mut alpha = frame.alpha.clone().unwrap_or_else(|| vec![255; w * h]);
    let back = (4 - frame.turn % 4) % 4;
    each_pixel(&mut alpha, w, |x, y, a| {
        let [u, v] = turned([(x as f32 + 0.5) / w as f32, (y as f32 + 0.5) / h as f32], back);
        let (fx, fy) = ((u * mw as f32 - 0.5).max(0.0), (v * mh as f32 - 0.5).max(0.0));
        let (x0, y0) = ((fx as usize).min(mw - 1), (fy as usize).min(mh - 1));
        let (x1, y1) = ((x0 + 1).min(mw - 1), (y0 + 1).min(mh - 1));
        let (ax, ay) = (fx - x0 as f32, fy - y0 as f32);
        let m = |x: usize, y: usize| matte[y * mw + x] as f32;
        let top = m(x0, y0) + (m(x1, y0) - m(x0, y0)) * ax;
        let bottom = m(x0, y1) + (m(x1, y1) - m(x0, y1)) * ax;
        *a = byte(*a as f32 * (top + (bottom - top) * ay) / 255.0);
    });
    Frame {
        alpha: Some(alpha),
        nv12: frame.nv12.clone(),
        ..*frame
    }
}

/// How many matte files a renderer keeps open, the last used: more layers with a matte each than this in one
/// picture would have files opened again on every frame.
const MATTE_FILES: usize = 16;

/// Reads saved mattes for the renderer, remembering the last result per layer.
#[derive(Default)]
pub(crate) struct Mattes {
    /// The files open, the one used last at the end; at most `MATTE_FILES`.
    open: Vec<(PathBuf, Opened)>,
    /// By slot: the last frame cut there and what it became.
    last: HashMap<usize, Cut>,
}

/// A frame cut by a matte file as that file was then.
struct Cut {
    source: Arc<Frame>,
    matte: PathBuf,
    stamp: Stamp,
    done: Arc<Frame>,
}

#[cfg(test)]
#[path = "tests/matte.rs"]
mod tests;

impl Mattes {
    /// The frame with the background removed. Unchanged when its frame was not analysed.
    pub fn apply(&mut self, slot: usize, frame: Arc<Frame>, matte: &Path) -> Result<Arc<Frame>> {
        // A later analysis writes over the file: what was read of it before is not used.
        let now = stamp(matte);
        if let Some(cut) = self.last.get(&slot)
            && Arc::ptr_eq(&cut.source, &frame)
            && cut.matte == matte
            && cut.stamp == now
        {
            return Ok(cut.done.clone());
        }
        let opened = self.opened(matte, now)?;
        let Some(bytes) = opened.at(frame.pts)? else {
            return Ok(frame);
        };
        let done = Arc::new(cut(&frame, &bytes, opened.size));
        let cut = Cut {
            source: frame,
            matte: matte.to_owned(),
            stamp: now,
            done: done.clone(),
        };
        self.last.insert(slot, cut);
        Ok(done)
    }

    /// Lets go of the results kept for the slots `kept` says no to.
    pub(crate) fn keep(&mut self, kept: impl Fn(usize) -> bool) {
        self.last.retain(|&slot, _| kept(slot));
    }

    /// The file `matte` open as it is `now`, made the last used. The one used longest ago is let go for it.
    fn opened(&mut self, matte: &Path, now: Stamp) -> Result<&mut Opened> {
        let found = self.open.iter().position(|(path, _)| path == matte);
        let entry = match found.map(|i| self.open.remove(i)) {
            Some(entry) if entry.1.stamp == now => entry,
            _ => {
                let opened = Opened::open(matte).with_context(|| format!("배경 제거 파일 {}", matte.display()))?;
                if self.open.len() >= MATTE_FILES {
                    self.open.remove(0);
                }
                (matte.to_owned(), opened)
            }
        };
        self.open.push(entry);
        Ok(&mut self.open.last_mut().expect("just pushed").1)
    }
}
