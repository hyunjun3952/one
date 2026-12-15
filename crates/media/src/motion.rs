//! Following movement in a clip: where an area of the picture goes (tracking) and how the camera shook
//! (stabilization). Both end as transform keyframes, which preview and export already draw.
use crate::compose::turned;
use crate::{Cursor, Frame, place};
use anyhow::{Context as _, Result, bail};
use one_core::{Clip, Ease, Keyframe, Project, Time, Transform};

/// One plane of grey values, without padding.
struct Grey {
    width: usize,
    height: usize,
    px: Vec<u8>,
}

impl Grey {
    fn luma(frame: &Frame) -> Self {
        let f = &frame.nv12;
        let (width, height, stride) = (f.width() as usize, f.height() as usize, f.stride(0));
        let mut px = Vec::with_capacity(width * height);
        for row in f.data(0).chunks(stride).take(height) {
            px.extend_from_slice(&row[..width]);
        }
        Self { width, height, px }
    }

    fn half(&self) -> Self {
        let (width, height) = (self.width / 2, self.height / 2);
        let mut px = Vec::with_capacity(width * height);
        for y in 0..height {
            let (a, b) = (&self.px[2 * y * self.width..], &self.px[(2 * y + 1) * self.width..]);
            for x in 0..width {
                let sum = a[2 * x] as u16 + a[2 * x + 1] as u16 + b[2 * x] as u16 + b[2 * x + 1] as u16;
                px.push(((sum + 2) / 4) as u8);
            }
        }
        Self { width, height, px }
    }
}

/// Full size, half and quarter: the search starts coarse.
type Levels = [Grey; 3];

fn levels(full: Grey) -> Levels {
    let half = full.half();
    let quarter = half.half();
    [full, half, quarter]
}

/// x, y, width and height in pixels.
type Rect = [i32; 4];

/// Difference between `rect` of `a` and the same rectangle moved by `by` in `b`. None when that leaves `b`.
fn difference(a: &Grey, b: &Grey, [x, y, w, h]: Rect, [dx, dy]: [i32; 2]) -> Option<u32> {
    let (bx, by) = (x + dx, y + dy);
    if bx < 0 || by < 0 || bx + w > b.width as i32 || by + h > b.height as i32 {
        return None;
    }
    let mut sum = 0;
    for row in 0..h as usize {
        let ra = &a.px[(y as usize + row) * a.width + x as usize..][..w as usize];
        let rb = &b.px[(by as usize + row) * b.width + bx as usize..][..w as usize];
        sum += ra.iter().zip(rb).map(|(&p, &q)| p.abs_diff(q) as u32).sum::<u32>();
    }
    Some(sum)
}

/// The move within `reach` of `around` that matches best.
fn best(a: &Grey, b: &Grey, rect: Rect, around: [i32; 2], reach: i32) -> Option<[i32; 2]> {
    let mut found: Option<(u32, [i32; 2])> = None;
    for dy in -reach..=reach {
        for dx in -reach..=reach {
            let by = [around[0] + dx, around[1] + dy];
            if let Some(s) = difference(a, b, rect, by)
                && found.is_none_or(|f| s < f.0)
            {
                found = Some((s, by));
            }
        }
    }
    found.map(|f| f.1)
}

/// How far the content of `rect` (full size pixels, inside the picture) moved from `a` to `b`, within
/// `radius` pixels, to a fraction of a pixel.
fn shift(a: &Levels, b: &Levels, rect: Rect, radius: i32) -> Option<[f32; 2]> {
    let mut d = [0, 0];
    for level in (0..3).rev() {
        let s = 1 << level;
        let r = [rect[0] / s, rect[1] / s, (rect[2] / s).max(1), (rect[3] / s).max(1)];
        // A step at a coarser level is two here, give or take one.
        let reach = if level == 2 { (radius + 3) / 4 } else { 2 };
        d = best(&a[level], &b[level], r, d, reach)?;
        if level > 0 {
            d = d.map(|v| v * 2);
        }
    }
    let at = |dx: i32, dy: i32| difference(&a[0], &b[0], rect, [d[0] + dx, d[1] + dy]).map(|s| s as f32);
    let centre = at(0, 0)?;
    // The difference grows about linearly away from the match: fit a V through the neighbours.
    let part = |before: Option<f32>, after: Option<f32>| match (before, after) {
        (Some(m), Some(p)) if m.max(p) > centre => ((m - p) / (2.0 * (m.max(p) - centre))).clamp(-0.5, 0.5),
        _ => 0.0,
    };
    Some([
        d[0] as f32 + part(at(-1, 0), at(1, 0)),
        d[1] as f32 + part(at(0, -1), at(0, 1)),
    ])
}

/// How the whole picture moved: the middle value of a 3 x 3 grid of blocks, so a subject moving across
/// does not count.
fn shake(a: &Levels, b: &Levels) -> [f32; 2] {
    const RADIUS: i32 = 48;
    let (w, h) = (a[0].width as i32, a[0].height as i32);
    let (bw, bh) = (w / 5, h / 5);
    let moves: Vec<[f32; 2]> = std::thread::scope(|scope| {
        let blocks: Vec<_> = (0..9)
            .map(|i| {
                let (cx, cy) = (w * (i % 3 + 1) / 4, h * (i / 3 + 1) / 4);
                scope.spawn(move || shift(a, b, [cx - bw / 2, cy - bh / 2, bw, bh], RADIUS))
            })
            .collect();
        blocks.into_iter().filter_map(|b| b.join().unwrap()).collect()
    });
    let middle = |axis: usize| {
        let mut v: Vec<f32> = moves.iter().map(|m| m[axis]).collect();
        v.sort_by(f32::total_cmp);
        v.get(v.len() / 2).copied().unwrap_or(0.0)
    };
    [middle(0), middle(1)]
}

/// How far each picture must move for the camera path to become its own weighted average over `radius`
/// frames either side. The window narrows at the ends, so the first and last pictures stay where they are.
fn smoothing_moves(moves: &[[f32; 2]], radius: usize) -> Vec<[f64; 2]> {
    let mut path = vec![[0.0f64; 2]];
    for m in moves {
        let last = *path.last().unwrap();
        path.push([last[0] + m[0] as f64, last[1] + m[1] as f64]);
    }
    let n = path.len();
    // Bell-shaped weights: a plain average lets a few percent of a fast shake through.
    let spread = (radius as f64 / 2.0).max(0.5);
    let weight = |k: usize| (-((k * k) as f64) / (2.0 * spread * spread)).exp();
    (0..n)
        .map(|i| {
            let r = radius.min(i).min(n - 1 - i);
            let total: f64 = (0..=2 * r).map(|j| weight(j.abs_diff(r))).sum();
            let mean = |axis: usize| {
                let sum: f64 = (0..=2 * r).map(|j| path[i - r + j][axis] * weight(j.abs_diff(r))).sum();
                sum / total
            };
            [mean(0) - path[i][0], mean(1) - path[i][1]]
        })
        .collect()
}

/// A move in the decoded picture as one in the upright picture, both as fractions of the picture.
fn upright(d: [f32; 2], turn: u8) -> [f32; 2] {
    let p = turned([0.5 + d[0], 0.5 + d[1]], (4 - turn % 4) % 4);
    [p[0] - 0.5, p[1] - 0.5]
}

fn values(t: &Transform) -> [f32; 8] {
    let [l, top, r, b] = t.crop;
    [t.x, t.y, t.scale, t.rotate, l, top, r, b]
}

/// Leaves out the keyframes that the line between their neighbours puts within a fifth of a 1080p pixel.
fn thin(keys: &[Keyframe]) -> Vec<Keyframe> {
    const CLOSE: f32 = 1e-4;
    // Bounds the work on a long straight stretch: one keyframe in 64 stays.
    const LONGEST: usize = 64;
    let Some(&first) = keys.first() else {
        return Vec::new();
    };
    let mut kept = vec![first];
    let mut from = 0;
    for to in 2..keys.len() {
        let (a, b) = (values(&keys[from].transform), values(&keys[to].transform));
        let span = (keys[to].at - keys[from].at) as f32;
        let fits = to - from <= LONGEST
            && (from + 1..to).all(|m| {
                let u = (keys[m].at - keys[from].at) as f32 / span;
                let v = values(&keys[m].transform);
                (0..8).all(|i| (a[i] + (b[i] - a[i]) * u - v[i]).abs() < CLOSE)
            });
        if !fits {
            kept.push(keys[to - 1]);
            from = to - 1;
        }
    }
    if keys.len() > 1 {
        kept.push(*keys.last().unwrap());
    }
    kept
}

/// Reads the picture of `clip` at `frames` frames of the timeline from `from` after its start, in order,
/// giving each its time after `from`. False when `progress` asked to stop.
fn read(
    project: &Project,
    clip: &Clip,
    from: Time,
    frames: usize,
    progress: &mut dyn FnMut(f32) -> bool,
    mut each: impl FnMut(Time, &Frame),
) -> Result<bool> {
    let media = project.media(clip.media).context("clip without media")?;
    if media.generated.is_some() || media.is_still() {
        bail!("영상 파일의 클립만 분석할 수 있습니다");
    }
    if clip.speed == 0 {
        bail!("정지 화면인 클립은 움직임이 없어 분석하지 않습니다");
    }
    let mut cursor = Cursor::open(&media.path)?;
    let frame = project.rate.frame_time(1);
    for i in 0..frames {
        if !progress(i as f32 / frames as f32) {
            return Ok(false);
        }
        let offset = project.rate.frame_time(i as i64);
        // Half a frame in, as `Project::layers` asks. A reversed clip is read backwards.
        let source = clip.source_at(from + offset);
        let source = if clip.speed > 0 {
            source + frame / 2
        } else {
            (source - frame / 2).max(clip.source_in)
        };
        let picture = cursor.frame_at(source)?;
        each(offset, &picture);
    }
    Ok(true)
}

/// `v` in canvas pixels turned clockwise by `degrees`, as a rotated clip turns its picture.
fn spun([x, y]: [f32; 2], degrees: f32) -> [f32; 2] {
    let (sin, cos) = degrees.to_radians().sin_cos();
    [x * cos - y * sin, x * sin + y * cos]
}

/// The largest move stabilization makes, as a fraction of the picture: it zooms in at most 1 / (1 - 2 x).
const FARTHEST: f64 = 0.08;

/// Keyframes that hold the picture of a shaking clip still while keeping its slow moves, zoomed in just
/// enough to hide the edges. They replace the clip's own, which they include. None when cancelled.
pub fn stabilize(project: &Project, clip: u32, progress: &mut dyn FnMut(f32) -> bool) -> Result<Option<Vec<Keyframe>>> {
    let c = project.clip(clip).context("no such clip")?;
    let frame = project.rate.frame_time(1);
    let frames = (c.duration / frame) as usize;
    let (mut previous, mut moves, mut size) = (None::<Levels>, Vec::new(), (0, 0, 0));
    let finished = read(project, c, 0, frames, progress, |_, picture| {
        let now = levels(Grey::luma(picture));
        size = (now[0].width as u32, now[0].height as u32, picture.turn);
        if let Some(before) = &previous {
            let d = shake(before, &now);
            moves.push(upright(
                [d[0] / now[0].width as f32, d[1] / now[0].height as f32],
                picture.turn,
            ));
        }
        previous = Some(now);
    })?;
    if !finished {
        return Ok(None);
    }
    if frames < 2 {
        bail!("클립이 너무 짧습니다");
    }
    let second = (one_core::SECOND / frame) as usize;
    let corrections: Vec<[f64; 2]> = smoothing_moves(&moves, second / 2)
        .into_iter()
        .map(|m| m.map(|v| v.clamp(-FARTHEST, FARTHEST)))
        .collect();
    let farthest = corrections.iter().flatten().fold(0.0f64, |m, v| m.max(v.abs()));
    let zoom = (1.0 / (1.0 - 2.0 * farthest)) as f32;
    let (cw, ch) = (project.size.0 as f32, project.size.1 as f32);
    let keys: Vec<Keyframe> = corrections
        .iter()
        .enumerate()
        .map(|(i, m)| {
            let at = project.rate.frame_time(i as i64);
            let base = c.transform_at(at);
            let scale = base.scale * zoom;
            let placed = place((size.0, size.1), size.2, project.size, &Transform { scale, ..base });
            // The picture moved along its own sides, which a rotated clip has turned on the canvas.
            let by = spun(
                [m[0] as f32 * placed.size[0], m[1] as f32 * placed.size[1]],
                base.rotate,
            );
            let transform = Transform {
                x: base.x + by[0] / cw,
                y: base.y + by[1] / ch,
                scale,
                ..base
            };
            Keyframe {
                at,
                transform,
                ease: Ease::Linear,
            }
        })
        .collect();
    Ok(Some(thin(&keys)))
}

/// The filmed clip under the adjustment layer and those that play on from it without a gap, as far as the
/// layer lasts.
fn followed<'a>(project: &'a Project, adjust: &Clip) -> Result<Vec<&'a Clip>> {
    let layers = project.layers(adjust.start);
    let mine = layers
        .iter()
        .position(|l| l.clip.id == adjust.id)
        .context("조정 레이어가 보이지 않습니다")?;
    let filmed = |c: &Clip| {
        project
            .media(c.media)
            .is_some_and(|m| m.generated.is_none() && !m.is_still())
    };
    let first = layers[..mine]
        .iter()
        .rev()
        .map(|l| l.clip)
        .find(|c| filmed(c))
        .context("아래에 따라갈 영상이 없습니다")?;
    let below = project
        .tracks
        .iter()
        .find(|t| t.clips.iter().any(|c| c.id == first.id))
        .context("no track")?;
    let mut targets = vec![first];
    for c in below.clips.iter().filter(|c| c.start > first.start) {
        let joined = targets.last().is_some_and(|last| last.end() == c.start);
        if !joined || c.start >= adjust.end() || !filmed(c) || c.speed == 0 {
            break;
        }
        targets.push(c);
    }
    Ok(targets)
}

/// The area being followed, from one picture to the next.
struct Follower<'a> {
    adjust: &'a Clip,
    size: (u32, u32),
    canvas: [f32; 2],
    /// The middle of the area as it was set, on a canvas of 1 by 1.
    middle: [f32; 2],
    base: Transform,
    /// Where the area is, as an offset of the adjustment layer.
    here: [f32; 2],
    /// Its middle and size in picture pixels.
    at: [f32; 2],
    rect_size: [i32; 2],
    /// The last picture, with the file and turn it came from.
    previous: Option<(u32, u8, Levels)>,
}

impl<'a> Follower<'a> {
    fn new(adjust: &'a Clip, size: (u32, u32)) -> Self {
        let [l, t, r, b] = adjust.look.area;
        let base = adjust.transform_at(0);
        Self {
            adjust,
            size,
            canvas: [size.0 as f32, size.1 as f32],
            middle: [(l + 1.0 - r) / 2.0, (t + 1.0 - b) / 2.0],
            base,
            here: [base.x, base.y],
            at: [0.0; 2],
            rect_size: [0; 2],
            previous: None,
        }
    }

    /// Looks for the area in `picture`, of the clip `target` shown as `under`, no further than `reach` from
    /// where it was. Returns where the adjustment layer has to be now.
    fn see(&mut self, target: &Clip, picture: &Frame, under: Transform, reach: i32) -> [f32; 2] {
        let now = levels(Grey::luma(picture));
        let (w, h) = (now[0].width, now[0].height);
        let placed = place((w as u32, h as u32), picture.turn, self.size, &under);
        let dims = [w as f32, h as f32];
        // A jump cut in one recording is followed across; another file is picked up where the area was.
        let before = self
            .previous
            .take()
            .filter(|(media, turn, p)| (*media, *turn, p[0].width, p[0].height) == (target.media, picture.turn, w, h));
        match before {
            None => {
                // The middle of the area, from canvas to picture pixels.
                let centre = [self.middle[0] + self.here[0], self.middle[1] + self.here[1]];
                let off = spun(
                    [0, 1].map(|a| centre[a] * self.canvas[a] - placed.centre[a]),
                    -under.rotate,
                );
                let u = [0, 1].map(|a| off[a] / placed.size[a] + 0.5);
                let d = turned(u, picture.turn);
                self.at = [d[0] * dims[0], d[1] * dims[1]];
                // The area along the sides of the picture: the box around it when the clip is rotated.
                let set = self.adjust.look.area;
                let area = [0, 1].map(|a| (1.0 - set[a] - set[a + 2]) * self.canvas[a] * self.base.scale);
                let (sin, cos) = (self.base.rotate - under.rotate).to_radians().sin_cos();
                let along = [
                    cos.abs() * area[0] + sin.abs() * area[1],
                    sin.abs() * area[0] + cos.abs() * area[1],
                ];
                let side = |a: usize, decoded: usize| along[a] / placed.size[a] * dims[decoded];
                let (sw, sh) = if picture.turn % 2 == 1 {
                    (side(1, 0), side(0, 1))
                } else {
                    (side(0, 0), side(1, 1))
                };
                self.rect_size = [(sw as i32).clamp(16, w as i32), (sh as i32).clamp(16, h as i32)];
            }
            Some((_, _, before)) => {
                let [rw, rh] = self.rect_size;
                let x = (self.at[0].round() as i32 - rw / 2).clamp(0, w as i32 - rw);
                let y = (self.at[1].round() as i32 - rh / 2).clamp(0, h as i32 - rh);
                if let Some(d) = shift(&before, &now, [x, y, rw, rh], reach) {
                    self.at = [self.at[0] + d[0], self.at[1] + d[1]];
                }
            }
        }
        self.previous = Some((target.media, picture.turn, now));
        // Back from picture pixels to the canvas.
        let u = turned([self.at[0] / dims[0], self.at[1] / dims[1]], (4 - picture.turn % 4) % 4);
        let off = spun([0, 1].map(|a| (u[a] - 0.5) * placed.size[a]), under.rotate);
        self.here = [0, 1].map(|a| (placed.centre[a] + off[a]) / self.canvas[a] - self.middle[a]);
        self.here
    }
}

/// Keyframes that move an adjustment layer so that its blur and mosaic area follows what is under it in
/// the video below, from the adjustment's start, on into the clips that follow on that track. None when
/// cancelled.
pub fn track(
    project: &Project,
    adjustment: u32,
    progress: &mut dyn FnMut(f32) -> bool,
) -> Result<Option<Vec<Keyframe>>> {
    const RADIUS: i32 = 64;
    let adjust = project.clip(adjustment).context("no such clip")?;
    let targets = followed(project, adjust)?;
    let frame = project.rate.frame_time(1);
    let end = adjust.end().min(targets.last().map_or(0, |c| c.end()));
    let whole = ((end - adjust.start) / frame).max(1) as f32;
    let mut follower = Follower::new(adjust, project.size);
    let mut keys = Vec::new();
    for target in targets {
        let start = target.start.max(adjust.start);
        let from = start - target.start;
        let frames = ((end.min(target.end()) - start) / frame) as usize;
        if frames == 0 {
            continue;
        }
        let done = (start - adjust.start) / frame;
        let mut going = |part: f32| progress((done as f32 + part * frames as f32) / whole);
        // Across a cut the target may have moved much further than from one frame to the next.
        let mut reach = if keys.is_empty() { RADIUS } else { 3 * RADIUS };
        let finished = read(project, target, from, frames, &mut going, |offset, picture| {
            let [x, y] = follower.see(target, picture, target.transform_at(from + offset), reach);
            reach = RADIUS;
            let after = start - adjust.start + offset;
            keys.push(Keyframe {
                at: after,
                transform: Transform {
                    x,
                    y,
                    ..adjust.transform_at(after)
                },
                ease: Ease::Linear,
            });
        })?;
        if !finished {
            return Ok(None);
        }
    }
    Ok(Some(thin(&keys)))
}
#[cfg(test)]
mod tests {
    use super::*;

    /// Smooth noise, the same everywhere it is asked for.
    fn texture(x: f32, y: f32) -> f32 {
        let cell = |x: i32, y: i32| {
            let mut v = (x as u32).wrapping_mul(0x9E37_79B9) ^ (y as u32).wrapping_mul(0x85EB_CA6B);
            v ^= v >> 15;
            v = v.wrapping_mul(0x2C1B_3C6D);
            v ^= v >> 12;
            (v & 255) as f32
        };
        // Cells of 3 pixels, blended linearly.
        let (fx, fy) = (x / 3.0, y / 3.0);
        let (ix, iy) = (fx.floor(), fy.floor());
        let (u, v) = (fx - ix, fy - iy);
        let (ix, iy) = (ix as i32, iy as i32);
        let top = cell(ix, iy) * (1.0 - u) + cell(ix + 1, iy) * u;
        let bottom = cell(ix, iy + 1) * (1.0 - u) + cell(ix + 1, iy + 1) * u;
        top * (1.0 - v) + bottom * v
    }

    /// The texture seen through a window whose top left is at `at`.
    fn picture(width: usize, height: usize, at: [f32; 2]) -> Levels {
        let px = (0..width * height)
            .map(|i| texture((i % width) as f32 + at[0], (i / width) as f32 + at[1]).round() as u8)
            .collect();
        levels(Grey { width, height, px })
    }

    #[test]
    fn a_moved_picture_is_found_to_a_tenth_of_a_pixel() {
        let a = picture(640, 360, [100.0, 100.0]);
        for d in [[3.3, -7.6], [21.5, 12.25], [-40.2, 5.7], [0.0, 0.0]] {
            // The window moving one way moves the content the other way.
            let b = picture(640, 360, [100.0 - d[0], 100.0 - d[1]]);
            let found = shift(&a, &b, [220, 130, 200, 100], 48).unwrap();
            let error = (found[0] - d[0]).hypot(found[1] - d[1]);
            assert!(error < 0.1, "{d:?} {found:?}");
        }
    }

    #[test]
    fn thinning_keeps_the_corners_of_a_path() {
        let key = |at: Time, x: f32| Keyframe {
            at,
            transform: Transform {
                x,
                ..Transform::default()
            },
            ease: Ease::Linear,
        };
        // Up for ten frames, then down for ten.
        let keys: Vec<Keyframe> = (0..=20)
            .map(|i| key(i, 0.01 * (10 - (10 - i as i32).abs()) as f32))
            .collect();
        let at: Vec<Time> = thin(&keys).iter().map(|k| k.at).collect();
        assert_eq!(at, [0, 10, 20]);
    }
}
