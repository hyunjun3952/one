//! Background removal. A portrait matting model (MODNet) finds the person in every source frame of a clip
//! once; the opacity is saved per frame, and preview and export read it back as the frame's alpha.
use crate::compose::{byte, parallel_rows, to_rgb, turned};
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

/// Finds the person in every source frame `clip` shows and saves the mattes in a new file in `dir`, with
/// those of the file's earlier analysis, whose frames are not worked out again. None when cancelled.
pub fn find_person(
    project: &Project,
    clip: u32,
    dir: &Path,
    infer: &Infer,
    progress: &mut dyn FnMut(f32) -> bool,
) -> Result<Option<Matte>> {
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
    // The new file holds all of the earlier one, so it takes its place: undo and older versions of the
    // project find what they had under the same name.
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
            let path = keep(&part, out, fresh)?;
            let before = media.matte.clone().filter(|m| m.path.is_file()).unwrap_or_default();
            Ok(Some(Matte { path, ..before }.with(range)))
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

/// Gives the finished `part` the name `earlier`, or `fresh` when there is none or it cannot be replaced: a
/// program holding the earlier file may not let it be, and then both stay.
fn keep(part: &Path, earlier: Option<PathBuf>, fresh: PathBuf) -> Result<PathBuf> {
    match earlier {
        Some(earlier) if std::fs::rename(part, &earlier).is_ok() => Ok(earlier),
        _ => {
            std::fs::rename(part, &fresh)?;
            Ok(fresh)
        }
    }
}

/// An open file of mattes: its picture size and where each frame time is.
struct Opened {
    archive: zip::ZipArchive<File>,
    size: (usize, usize),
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
        archive.by_name(SIZE)?.read_to_string(&mut text)?;
        let size = text
            .split_once(' ')
            .and_then(|(w, h)| Some((w.parse().ok()?, h.parse().ok()?)))
            .context("matte file without its size")?;
        let times = (0..archive.len())
            .filter_map(|i| Some((archive.name_for_index(i)?.ok()?.parse().ok()?, i)))
            .collect();
        Ok(Self {
            archive,
            size,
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
        let mut bytes = Vec::with_capacity(self.size.0 * self.size.1);
        self.archive.by_index(i)?.read_to_end(&mut bytes)?;
        ensure!(bytes.len() == self.size.0 * self.size.1, "damaged matte file");
        Ok(Some(bytes))
    }
}

/// The frame with its opacity multiplied by the matte, scaled up and turned to the decoded picture.
fn cut(frame: &Frame, matte: &[u8], (mw, mh): (usize, usize)) -> Frame {
    let (w, h) = (frame.nv12.width() as usize, frame.nv12.height() as usize);
    let mut alpha = frame.alpha.clone().unwrap_or_else(|| vec![255; w * h]);
    let back = (4 - frame.turn % 4) % 4;
    parallel_rows(&mut alpha, w, |first, rows| {
        for (j, line) in rows.chunks_mut(w).enumerate() {
            let y = first + j;
            for (x, a) in line.iter_mut().enumerate() {
                let [u, v] = turned([(x as f32 + 0.5) / w as f32, (y as f32 + 0.5) / h as f32], back);
                let (fx, fy) = ((u * mw as f32 - 0.5).max(0.0), (v * mh as f32 - 0.5).max(0.0));
                let (x0, y0) = ((fx as usize).min(mw - 1), (fy as usize).min(mh - 1));
                let (x1, y1) = ((x0 + 1).min(mw - 1), (y0 + 1).min(mh - 1));
                let (ax, ay) = (fx - x0 as f32, fy - y0 as f32);
                let m = |x: usize, y: usize| matte[y * mw + x] as f32;
                let top = m(x0, y0) + (m(x1, y0) - m(x0, y0)) * ax;
                let bottom = m(x0, y1) + (m(x1, y1) - m(x0, y1)) * ax;
                *a = byte(*a as f32 * (top + (bottom - top) * ay) / 255.0);
            }
        }
    });
    Frame {
        alpha: Some(alpha),
        nv12: frame.nv12.clone(),
        ..*frame
    }
}

/// Reads saved mattes for the renderer, remembering the last result per layer.
#[derive(Default)]
pub(crate) struct Mattes {
    open: HashMap<PathBuf, Opened>,
    last: HashMap<usize, (Arc<Frame>, Arc<Frame>)>,
}

impl Mattes {
    /// The frame with the background removed. Unchanged when its frame was not analysed.
    pub fn apply(&mut self, slot: usize, frame: Arc<Frame>, matte: &Path) -> Result<Arc<Frame>> {
        if self.open.get(matte).is_some_and(|o| o.stamp != stamp(matte)) {
            self.open.remove(matte);
            self.last.clear();
        }
        if let Some((_, done)) = self.last.get(&slot).filter(|(source, _)| Arc::ptr_eq(source, &frame)) {
            return Ok(done.clone());
        }
        if !self.open.contains_key(matte) {
            let opened = Opened::open(matte).with_context(|| format!("배경 제거 파일 {}", matte.display()))?;
            self.open.insert(matte.to_owned(), opened);
        }
        let opened = self.open.get_mut(matte).unwrap();
        let Some(bytes) = opened.at(frame.pts)? else {
            return Ok(frame);
        };
        let done = Arc::new(cut(&frame, &bytes, opened.size));
        self.last.insert(slot, (frame, done.clone()));
        Ok(done)
    }
}
