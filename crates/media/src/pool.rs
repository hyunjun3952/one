//! Memory for pictures that is used again. A fresh buffer costs a page fault for every 4 KB of it, about 1 ms for a
//! 1080p picture, and each picture shown goes through several.
use anyhow::{Context as _, Result, bail, ensure};
use ff::{ffi, frame, util::format::Pixel};
use ffmpeg_next as ff;
use std::ffi::c_void;
use std::ptr::NonNull;
use std::sync::{Arc, LazyLock, Mutex, PoisonError, Weak};

/// What an error says when there is no memory for a picture.
pub(crate) const FULL: &str = "메모리가 부족합니다";

/// Fails when taking `size` bytes would leave next to nothing for everything else: a large picture can be done without,
/// but the program or the graphics driver ends when it does not get a few bytes. Small sizes are not looked at.
pub fn leave_some(size: usize) -> Result<()> {
    const LARGE: usize = 64 << 20;
    const SPARE: usize = 512 << 20;
    if size >= LARGE && !fits(size.saturating_add(SPARE)) {
        // Windows may enlarge the page file for what does not fit yet: only taking it tells. Given back at once, and
        // never touched. One at a time: the threads of a decoder ask together.
        static ASKING: Mutex<()> = Mutex::new(());
        let _asking = ASKING.lock().unwrap_or_else(PoisonError::into_inner);
        Vec::<u8>::new()
            .try_reserve_exact(size.saturating_add(SPARE))
            .ok()
            .context(FULL)?;
    }
    Ok(())
}

/// `most` bytes on a PC with 16 GB of memory (some of which the graphics may have), less in step on a smaller one, and
/// at least three eighths.
pub(crate) fn in_step(most: usize) -> usize {
    static INSTALLED: LazyLock<usize> = LazyLock::new(installed);
    portion(most, *INSTALLED)
}

fn portion(most: usize, installed: usize) -> usize {
    const WHOLE: usize = 15 << 10;
    (most * (installed >> 20).min(WHOLE) / WHOLE).max(most / 8 * 3)
}

/// The memory of the PC in bytes, or the most there can be where that is not known.
#[cfg(windows)]
fn installed() -> usize {
    status().map_or(usize::MAX, |status| status[1] as usize)
}

#[cfg(not(windows))]
fn installed() -> usize {
    let told = std::fs::read_to_string("/proc/meminfo").unwrap_or_default();
    let kilobytes = told
        .strip_prefix("MemTotal:")
        .and_then(|rest| rest.split_whitespace().next()?.parse().ok());
    kilobytes.map_or(usize::MAX, |kilobytes: usize| kilobytes << 10)
}

/// MEMORYSTATUSEX: its own length first, `ullTotalPhys` the second and `ullAvailPageFile` the fifth.
#[cfg(windows)]
fn status() -> Option<[u64; 8]> {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GlobalMemoryStatusEx(status: *mut [u64; 8]) -> i32;
    }
    let mut status = [0; 8];
    status[0] = size_of_val(&status) as u64;
    // SAFETY: the array is as long as the structure, which holds only numbers.
    (unsafe { GlobalMemoryStatusEx(&mut status) } != 0).then_some(status)
}

/// Whether Windows says that the program may take `size` bytes. Taking them to see counts as used meanwhile: opening a
/// file showed 576 MB more than it needs, which a PC with little memory makes room for.
#[cfg(windows)]
fn fits(size: usize) -> bool {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn QueryInformationJobObject(
            job: *const c_void,
            class: i32,
            limits: *mut [u64; 18],
            size: u32,
            written: *mut u32,
        ) -> i32;
    }
    // JOBOBJECT_EXTENDED_LIMIT_INFORMATION, which stays zero outside a job. The status does not count its limits.
    let mut limits = [0; 18];
    const MEMORY_LIMITS: u64 = 0x100 | 0x200;
    // SAFETY: the array is as long as the structure, which holds only numbers, and no job stands for this program's.
    unsafe {
        let long = size_of_val(&limits) as u32;
        QueryInformationJobObject(std::ptr::null(), 9, &mut limits, long, std::ptr::null_mut());
    }
    limits[2] & MEMORY_LIMITS == 0 && status().is_some_and(|status| status[4] >= size as u64)
}

/// Elsewhere memory that is never touched is not taken.
#[cfg(not(windows))]
fn fits(_: usize) -> bool {
    false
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
    size: usize,
    idle: Mutex<Vec<Memory>>,
}

/// What `av_malloc` gave. FFmpeg's own `AVBufferPool` never frees one while the pool is in use: the 256 MB read for
/// stepping back stayed for as long as anything had pictures of that size.
struct Memory(NonNull<u8>);

// SAFETY: memory that nothing else points to may be used and freed on any thread.
unsafe impl Send for Memory {}

impl Drop for Memory {
    fn drop(&mut self) {
        // SAFETY: `av_malloc` gave it, and it is freed once, here.
        unsafe { ffi::av_free(self.0.as_ptr().cast()) }
    }
}

impl Buffers {
    /// How many wait to be used again: enough that playing on takes no fresh memory.
    fn most_idle(&self) -> usize {
        const IDLE: usize = 64 << 20;
        (IDLE / self.size).clamp(2, 32)
    }

    /// A buffer of `size` bytes, which `back` gets when its last reference is let go.
    fn get(self: &Arc<Self>) -> Result<*mut ffi::AVBufferRef> {
        let idle = self.idle.lock().unwrap_or_else(PoisonError::into_inner).pop();
        let memory = match idle {
            Some(memory) => memory,
            // SAFETY: only takes memory.
            None => Memory(NonNull::new(unsafe { ffi::av_malloc(self.size) }.cast()).context(FULL)?),
        };
        let pool = Weak::into_raw(Arc::downgrade(self)).cast_mut();
        // SAFETY: the memory is `size` long. It and the reference to the pool are the buffer's until `back` gets them.
        let buffer = unsafe { ffi::av_buffer_create(memory.0.as_ptr(), self.size, Some(back), pool.cast(), 0) };
        if buffer.is_null() {
            // SAFETY: there is no buffer to own the reference made above.
            drop(unsafe { Weak::from_raw(pool) });
            bail!(FULL);
        }
        std::mem::forget(memory);
        Ok(buffer)
    }
}

/// Takes the memory of a buffer nobody uses any more back into its pool, or frees it when enough wait there.
unsafe extern "C" fn back(pool: *mut c_void, data: *mut u8) {
    // SAFETY: called once for each buffer made by `get`, with what it gave the buffer.
    let (pool, memory) = unsafe { (Weak::from_raw(pool.cast::<Buffers>()), NonNull::new(data).map(Memory)) };
    if let (Some(pool), Some(memory)) = (pool.upgrade(), memory) {
        let mut idle = pool.idle.lock().unwrap_or_else(PoisonError::into_inner);
        if idle.len() < pool.most_idle() {
            idle.push(memory);
        } else {
            // Others need not wait for it to be freed.
            drop(idle);
            drop(memory);
        }
    }
}

/// The pools in use, one for each size.
static POOLS: Mutex<Vec<Weak<Buffers>>> = Mutex::new(Vec::new());

impl Pool {
    fn of(size: usize) -> Self {
        let mut pools = POOLS.lock().unwrap_or_else(PoisonError::into_inner);
        pools.retain(|pool| pool.strong_count() > 0);
        if let Some(pool) = pools.iter().filter_map(Weak::upgrade).find(|pool| pool.size == size) {
            return Self(pool);
        }
        let made = Arc::new(Buffers {
            size,
            idle: Mutex::default(),
        });
        pools.push(Arc::downgrade(&made));
        Self(made)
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
                other => other.insert(Self::of(size)),
            };
            let buffer = pool.0.get()?;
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
