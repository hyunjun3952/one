//! HDR pictures (PQ or HLG, BT.2020) shown as BT.709 SDR. Each colour is looked up in a table built once, and
//! highlights brighter than paper white are rolled off into the room left above it instead of clipping.
use anyhow::{Result, ensure};
use ffmpeg_next::{ffi, format::Pixel, frame, software};
use rayon::prelude::*;
use std::sync::OnceLock;

/// Nits of HDR reference white (BT.2408).
const PAPER: f32 = 203.0;
/// Light up to this part of paper white is shown as it is; above it the curve bends.
const KNEE: f32 = 0.75;
/// The brightest light that is still told apart, in nits.
const PEAK: f32 = 1000.0;
/// Table points an axis: one every 16 codes of a 10-bit value.
const POINTS: usize = 65;

/// Y, Cb and Cr of SDR times 64 (and a fourth, unused, for whole vectors), for every point of HDR Y, Cb and Cr.
type Table = Vec<[u16; 4]>;

#[derive(Clone, Copy)]
struct Signal {
    pq: bool,
    full_range: bool,
}

fn table(signal: Signal) -> &'static Table {
    static TABLES: [OnceLock<Table>; 4] = [const { OnceLock::new() }; 4];
    TABLES[usize::from(signal.pq) * 2 + usize::from(signal.full_range)].get_or_init(|| {
        (0..POINTS * POINTS * POINTS)
            .into_par_iter()
            .map(|i| {
                let code = |v: usize| (v * 16) as f32;
                convert(
                    signal,
                    [code(i / POINTS / POINTS), code(i / POINTS % POINTS), code(i % POINTS)],
                )
            })
            .collect()
    })
}

/// Linear light in nits of an HDR signal of 0 to 1.
fn light(pq: bool, rgb: [f32; 3]) -> [f32; 3] {
    if pq {
        const M1: f32 = 0.159_301_76;
        const M2: f32 = 78.84375;
        const C1: f32 = 0.835_937_5;
        const C2: f32 = 18.851_563;
        const C3: f32 = 18.6875;
        rgb.map(|v| {
            let p = v.powf(1.0 / M2);
            10_000.0 * ((p - C1).max(0.0) / (C2 - C3 * p)).powf(1.0 / M1)
        })
    } else {
        // HLG: the camera curve undone, then the display's gamma on the brightness (BT.2100, 1000 nits).
        const A: f32 = 0.178_832_77;
        const B: f32 = 0.284_668_92;
        const C: f32 = 0.559_910_7;
        let scene = rgb.map(|v| {
            if v <= 0.5 {
                v * v / 3.0
            } else {
                (((v - C) / A).exp() + B) / 12.0
            }
        });
        let y = 0.2627 * scene[0] + 0.678 * scene[1] + 0.0593 * scene[2];
        let gain = 1000.0 * y.max(0.0).powf(0.2);
        scene.map(|v| v * gain)
    }
}

/// Paper white is 1. What is under `KNEE` stays; up to `PEAK` bends into what is left below full white.
fn roll_off(x: f32) -> f32 {
    if x <= KNEE {
        return x;
    }
    let peak = PEAK / PAPER;
    let u = ((x - KNEE) / (peak - KNEE)).min(1.0);
    // The curve leaves the straight part at the same slope.
    let c = (1.0 - KNEE) / (peak - 1.0);
    KNEE + (1.0 - KNEE) * u * (1.0 + c) / (u + c)
}

/// One table entry: 10-bit BT.2020 HDR codes to BT.709 limited range.
fn convert(signal: Signal, [y, cb, cr]: [f32; 3]) -> [u16; 4] {
    let (y, cb, cr) = if signal.full_range {
        (y / 1023.0, (cb - 512.0) / 1023.0, (cr - 512.0) / 1023.0)
    } else {
        ((y - 64.0) / 876.0, (cb - 512.0) / 896.0, (cr - 512.0) / 896.0)
    };
    let rgb = [y + 1.4746 * cr, y - 0.164_553 * cb - 0.571_353 * cr, y + 1.8814 * cb];
    let [r, g, b] = light(signal.pq, rgb.map(|v| v.clamp(0.0, 1.0))).map(|v| v / PAPER);
    let linear = [
        1.6605 * r - 0.5876 * g - 0.0728 * b,
        -0.1246 * r + 1.1329 * g - 0.0083 * b,
        -0.0182 * r - 0.1006 * g + 1.1187 * b,
    ]
    .map(|v| v.max(0.0));
    // The brightest channel is bent and the others follow, which keeps the hue.
    let top = linear[0].max(linear[1]).max(linear[2]);
    let scale = if top > 0.0 { roll_off(top) / top } else { 0.0 };
    let [r, g, b] = linear.map(|v| (v * scale).min(1.0).powf(1.0 / 2.4));
    let y = 0.2126 * r + 0.7152 * g + 0.0722 * b;
    let out = [
        16.0 + 219.0 * y,
        128.0 + 224.0 * (b - y) / 1.8556,
        128.0 + 224.0 * (r - y) / 1.5748,
        0.0,
    ];
    out.map(|v| (v.clamp(0.0, 255.0) * 64.0).round() as u16)
}

/// The entry for 10-bit codes, between the table's points along a tetrahedron, in whole numbers. Without a
/// branch: the fractions of a noisy picture fall in no order a processor could guess.
#[inline]
fn look_up(table: &[[u16; 4]], y: u16, cb: u16, cr: u16) -> [u8; 3] {
    const STEP: [u32; 3] = [(POINTS * POINTS) as u32, POINTS as u32, 1];
    let at = (y >> 4) as usize * STEP[0] as usize + (cb >> 4) as usize * STEP[1] as usize + (cr >> 4) as usize;
    // Each fraction above the step of its axis, so that sorting them keeps the two together.
    let part = |v: u16, step: u32| ((v & 15) as u32) << 16 | step;
    let (a, b, c) = (part(y, STEP[0]), part(cb, STEP[1]), part(cr, STEP[2]));
    let (a, b) = (a.max(b), a.min(b));
    let (b, c) = (b.max(c), b.min(c));
    let (a, b) = (a.max(b), a.min(b));
    let step = |v: u32| (v & 0xffff) as usize;
    // A code of 1023 is in the last cell, so no step leaves the table.
    let corners = [
        at,
        at + step(a),
        at + step(a) + step(b),
        at + (STEP[0] + STEP[1] + STEP[2]) as usize,
    ];
    let weights = [16 - (a >> 16), (a >> 16) - (b >> 16), (b >> 16) - (c >> 16), c >> 16];
    let mut sum = [1u32 << 9; 4];
    for (corner, weight) in corners.into_iter().zip(weights) {
        for (s, v) in sum.iter_mut().zip(table[corner]) {
            *s += v as u32 * weight;
        }
    }
    [(sum[0] >> 10) as u8, (sum[1] >> 10) as u8, (sum[2] >> 10) as u8]
}
/// An HDR picture as BT.709 SDR NV12 in limited range, `width` wide.
pub(crate) fn to_sdr(raw: &frame::Video, width: u32) -> Result<frame::Video> {
    // NVDEC gives P010 and the software decoders planar 4:2:0; anything else is made into that first.
    let converted;
    let raw = if matches!(raw.format(), Pixel::P010LE | Pixel::YUV420P10LE) {
        raw
    } else {
        let flags = software::scaling::Flags::BILINEAR;
        let (w, h) = (raw.width(), raw.height());
        let mut out = frame::Video::empty();
        software::scaling::Context::get(raw.format(), w, h, Pixel::YUV420P10LE, w, h, flags)?.run(raw, &mut out)?;
        unsafe { (*out.as_mut_ptr()).color_trc = (*raw.as_ptr()).color_trc };
        unsafe { (*out.as_mut_ptr()).color_range = (*raw.as_ptr()).color_range };
        converted = out;
        &converted
    };
    let pq = unsafe { (*raw.as_ptr()).color_trc } == ffi::AVColorTransferCharacteristic::AVCOL_TRC_SMPTE2084;
    let full_range = unsafe { (*raw.as_ptr()).color_range } == ffi::AVColorRange::AVCOL_RANGE_JPEG;
    let table = table(Signal { pq, full_range });

    let semi = raw.format() == Pixel::P010LE;
    let (from, height) = (raw.width() as usize, raw.height() as usize);
    let width = width as usize;
    // 16-bit samples of a plane's row, `skip` apart from `first`, as 10-bit codes.
    let read = |plane: usize, row: usize, first: usize, skip: usize, out: &mut [u16]| {
        let line = &raw.data(plane)[row * raw.stride(plane)..][first * 2..];
        let shift = if semi { 6 } else { 0 };
        for (v, sample) in out.iter_mut().zip(line.chunks(skip * 2)) {
            *v = (u16::from_le_bytes([sample[0], sample[1]]) >> shift).min(1023);
        }
    };
    let mut out = frame::Video::new(Pixel::NV12, width as u32, height as u32);
    let (luma_stride, chroma_stride) = (out.stride(0), out.stride(1));
    ensure!(!unsafe { (*out.as_ptr()).data[0] }.is_null(), "out of memory");
    // Two planes of one frame, which do not overlap.
    let (luma, chroma) = unsafe {
        let f = out.as_mut_ptr();
        (
            std::slice::from_raw_parts_mut((*f).data[0], luma_stride * height),
            std::slice::from_raw_parts_mut((*f).data[1], chroma_stride * height.div_ceil(2)),
        )
    };
    let half = from.div_ceil(2);
    luma.par_chunks_mut(luma_stride * 2)
        .zip(chroma.par_chunks_mut(chroma_stride))
        .enumerate()
        .for_each(|(pair, (luma, chroma))| {
            let (mut y, mut cb, mut cr) = (vec![0u16; from], vec![0u16; half], vec![0u16; half]);
            if semi {
                read(1, pair, 0, 2, &mut cb);
                read(1, pair, 1, 2, &mut cr);
            } else {
                read(1, pair, 0, 1, &mut cb);
                read(2, pair, 0, 1, &mut cr);
            }
            // The source pixel an output pixel shows: pixels that are not square are stretched.
            let source = |x: usize| if width == from { x } else { x * from / width };
            for (i, line) in luma.chunks_mut(luma_stride).enumerate() {
                read(0, (pair * 2 + i).min(height - 1), 0, 1, &mut y);
                for (x, out) in line[..width].chunks_mut(2).enumerate() {
                    for (j, out) in out.iter_mut().enumerate() {
                        let s = source(x * 2 + j);
                        let [light, u, v] = look_up(table, y[s], cb[s / 2], cr[s / 2]);
                        *out = light;
                        if i == 0 && j == 0 {
                            chroma[x * 2..][..2].copy_from_slice(&[u, v]);
                        }
                    }
                }
            }
        });
    unsafe {
        let f = out.as_mut_ptr();
        (*f).colorspace = ffi::AVColorSpace::AVCOL_SPC_BT709;
        (*f).color_primaries = ffi::AVColorPrimaries::AVCOL_PRI_BT709;
        (*f).color_trc = ffi::AVColorTransferCharacteristic::AVCOL_TRC_BT709;
        (*f).color_range = ffi::AVColorRange::AVCOL_RANGE_MPEG;
    }
    Ok(out)
}
