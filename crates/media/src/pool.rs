//! Memory for pictures that is used again. A fresh buffer costs a page fault for every 4 KB of it, about 1 ms for a
//! 1080p picture, and each picture shown goes through several.
use anyhow::{Context as _, Result, ensure};
use ff::{ffi, frame, util::format::Pixel};
use ffmpeg_next as ff;
use std::sync::{Arc, Mutex, PoisonError, Weak};

/// What an error says when there is no memory for a picture.
pub(crate) const FULL: &str = "메모리가 부족합니다";

/// Fails when taking `size` bytes would leave next to nothing for everything else: a large picture can be done without,
/// but the program or the graphics driver ends when it does not get a few bytes. Small sizes are not looked at.
pub fn leave_some(size: usize) -> Result<()> {
    const LARGE: usize = 64 << 20;
    const SPARE: usize = 512 << 20;
    if size >= LARGE {
        // Given back at once, and never touched.
        Vec::<u8>::new()
            .try_reserve_exact(size.saturating_add(SPARE))
            .ok()
            .context(FULL)?;
    }
    Ok(())
}

/// Makes room in `bytes` for `size` of them in all. A `Vec` that grows by itself ends the program when it cannot, and
/// a large picture takes hundreds of megabytes.
pub(crate) fn make_room(bytes: &mut Vec<u8>, size: usize) -> Result<()> {
    let more = size.saturating_sub(bytes.len());
    leave_some(more)?;
    bytes.try_reserve_exact(more).ok().context(FULL)
}

/// `size` zeros, for one value of every pixel.
pub(crate) fn filled(size: usize) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    make_room(&mut bytes, size)?;
    bytes.resize(size, 0);
    Ok(bytes)
}

/// Buffers of one size, which come back when the last picture in them is let go. All who ask for the same size share
/// them, so that what one is done with serves the next; they are freed once nobody holds the pool.
pub(crate) struct Pool(Arc<Buffers>);

struct Buffers {
    pool: *mut ffi::AVBufferPool,
    size: usize,
}

// SAFETY: FFmpeg's buffer pools may be used and given back to from any thread, and the size never changes.
unsafe impl Send for Buffers {}
// SAFETY: as above.
unsafe impl Sync for Buffers {}

impl Drop for Buffers {
    fn drop(&mut self) {
        // Buffers still in use are freed when they come back.
        // SAFETY: the pool was made by `av_buffer_pool_init` and is uninitialised once, here.
        unsafe { ffi::av_buffer_pool_uninit(&mut self.pool) }
    }
}

/// The pools in use, one for each size.
static POOLS: Mutex<Vec<Weak<Buffers>>> = Mutex::new(Vec::new());

impl Pool {
    fn of(size: usize) -> Result<Self> {
        let mut pools = POOLS.lock().unwrap_or_else(PoisonError::into_inner);
        pools.retain(|pool| pool.strong_count() > 0);
        if let Some(pool) = pools.iter().filter_map(Weak::upgrade).find(|pool| pool.size == size) {
            return Ok(Self(pool));
        }
        // SAFETY: makes an empty pool, which `Buffers` owns.
        let pool = unsafe { ffi::av_buffer_pool_init(size, None) };
        ensure!(!pool.is_null(), FULL);
        let made = Arc::new(Buffers { pool, size });
        pools.push(Arc::downgrade(&made));
        Ok(Self(made))
    }

    /// A picture in memory of the pool in `kept`, which is replaced for another size. What the picture shows is
    /// not set: it may be an earlier one.
    pub(crate) fn picture(kept: &mut Option<Self>, format: Pixel, (w, h): (u32, u32)) -> Result<frame::Video> {
        // Bytes after the end of each row that vector code may write to, and after the last.
        const ALIGN: i32 = 64;
        let (pixels, w, h) = (ffi::AVPixelFormat::from(format), w as i32, h as i32);
        let mut out = frame::Video::empty();
        // SAFETY: `out` is empty and owns what is put in it: a buffer of the pool, whose reference it frees, filled
        // with a layout that ends within the size the buffer was made with.
        unsafe {
            let size = ffi::av_image_get_buffer_size(pixels, w, h, ALIGN);
            ensure!(size > 0, "a picture of unknown size");
            let size = (size + ALIGN) as usize;
            leave_some(size)?;
            let pool = match kept {
                Some(pool) if pool.0.size == size => pool,
                other => other.insert(Self::of(size)?),
            };
            let buffer = ffi::av_buffer_pool_get(pool.0.pool);
            ensure!(!buffer.is_null(), FULL);
            let f = out.as_mut_ptr();
            (*f).buf[0] = buffer;
            let (data, stride) = ((*f).data.as_mut_ptr(), (*f).linesize.as_mut_ptr());
            let filled = ffi::av_image_fill_arrays(data, stride, (*buffer).data, pixels, w, h, ALIGN);
            ensure!(filled >= 0, "out of memory");
            ((*f).format, (*f).width, (*f).height) = (pixels as i32, w, h);
        }
        Ok(out)
    }

    /// The pixels of an NV12 picture in memory of their own.
    pub(crate) fn copy(kept: &mut Option<Self>, from: &frame::Video) -> Result<frame::Video> {
        let mut out = Self::picture(kept, Pixel::NV12, (from.width(), from.height()))?;
        let (w, h) = (from.width() as usize, from.height() as usize);
        for (plane, bytes, rows) in [(0, w, h), (1, w.div_ceil(2) * 2, h.div_ceil(2))] {
            let (stride, to) = (from.stride(plane), out.stride(plane));
            let lines = out.data_mut(plane).chunks_mut(to).zip(from.data(plane).chunks(stride));
            for (line, from) in lines.take(rows) {
                line[..bytes].copy_from_slice(&from[..bytes]);
            }
        }
        Ok(out)
    }
}

/// `picture` in the memory it is in, to be read only: [`own`] before a change. Without what its decoder said of it, its
/// kind and captions, which an encoder would act on.
pub(crate) fn share(picture: &frame::Video) -> Result<frame::Video> {
    let mut out = frame::Video::empty();
    // SAFETY: `picture` is an allocated frame, only read. `out` is empty and gets a reference of its own to each of the
    // buffers that the pointers copied with them lead into.
    unsafe {
        let (from, to) = (&*picture.as_ptr(), &mut *out.as_mut_ptr());
        for (to, &from) in to.buf.iter_mut().zip(&from.buf) {
            if !from.is_null() {
                *to = ffi::av_buffer_ref(from);
                ensure!(!to.is_null(), "out of memory");
            }
        }
        (to.data, to.linesize) = (from.data, from.linesize);
        (to.format, to.width, to.height) = (from.format, from.width, from.height);
    }
    Ok(out)
}

/// Whether nothing else reads the memory of `picture`.
pub(crate) fn is_own(picture: &mut frame::Video) -> bool {
    // SAFETY: only reads the counts of the buffers of a frame of our own.
    unsafe { ffi::av_frame_is_writable(picture.as_mut_ptr()) > 0 }
}

/// Whether the lines of `picture` follow each other in memory. Raw video may be stored bottom up, its lines at negative
/// distances: slices of a plane cannot hold that, only swscale reads it.
pub(crate) fn is_top_down(picture: &frame::Video) -> bool {
    // SAFETY: only reads the line sizes of an allocated frame.
    unsafe { (*picture.as_ptr()).linesize }.iter().all(|&line| line >= 0)
}

#[cfg(test)]
#[path = "tests/pool.rs"]
mod tests;
