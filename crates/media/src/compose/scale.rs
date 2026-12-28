//! Resizing and converting frames with libswscale.
use super::*;

/// A scaler on all cores, which `software::scaling::Context` cannot be told to do.
pub(crate) struct Scaler {
    source: Pixel,
    format: Pixel,
    pub(super) from: (u32, u32),
    pub(super) to: (u32, u32),
    context: *mut ffi::SwsContext,
    pool: Option<Pool>,
}

// SAFETY: the context belongs to this value alone and is only used through `&mut self`.
unsafe impl Send for Scaler {}

impl Scaler {
    pub(super) fn new(from: (u32, u32), to: (u32, u32), filter: software::scaling::Flags) -> Result<Self> {
        Self::to_format(from, to, Pixel::NV12, filter)
    }

    /// Like `new`, writing `format`.
    pub(crate) fn to_format(
        from: (u32, u32),
        to: (u32, u32),
        format: Pixel,
        filter: software::scaling::Flags,
    ) -> Result<Self> {
        Self::between((Pixel::NV12, from), (format, to), filter)
    }

    /// Whether it was made for pictures like `from` and makes them `to`.
    pub(crate) fn is_for(&self, from: (Pixel, (u32, u32)), to: (Pixel, (u32, u32))) -> bool {
        (self.source, self.from) == from && (self.format, self.to) == to
    }

    /// Reads pictures of one format and size and writes them in another.
    pub(crate) fn between(
        (source, from): (Pixel, (u32, u32)),
        (format, to): (Pixel, (u32, u32)),
        filter: software::scaling::Flags,
    ) -> Result<Self> {
        // SAFETY: a fresh context, set up and initialised before use; dropping frees it on any path.
        unsafe {
            let context = ffi::sws_alloc_context();
            ensure!(!context.is_null(), "no memory for a scaler");
            let scaler = Self {
                source,
                format,
                from,
                to,
                context,
                pool: None,
            };
            let source = ffi::AVPixelFormat::from(source) as i64;
            let target = ffi::AVPixelFormat::from(format) as i64;
            for (name, value) in [
                (c"srcw", from.0 as i64),
                (c"srch", from.1 as i64),
                (c"src_format", source),
                (c"dstw", to.0 as i64),
                (c"dsth", to.1 as i64),
                (c"dst_format", target),
                (c"sws_flags", filter.bits() as i64),
                (c"threads", 0),
            ] {
                ensure!(
                    ffi::av_opt_set_int(context.cast(), name.as_ptr(), value, 0) >= 0,
                    "scaler option {name:?}"
                );
            }
            ensure!(
                ffi::sws_init_context(context, std::ptr::null_mut(), std::ptr::null_mut()) >= 0,
                "the scaler did not start"
            );
            Ok(scaler)
        }
    }

    pub(crate) fn run(&mut self, from: &frame::Video) -> Result<frame::Video> {
        let mut out = Pool::picture(&mut self.pool, self.format, self.to)?;
        // SAFETY: both frames are allocated in the formats and sizes the context was made for.
        unsafe {
            // The same colour tags on both sides, so that only the size changes.
            ensure!(
                ffi::av_frame_copy_props(out.as_mut_ptr(), from.as_ptr()) >= 0,
                "copy the picture's properties"
            );
            ensure!(
                ffi::sws_scale_frame(self.context, out.as_mut_ptr(), from.as_ptr()) >= 0,
                "scale the picture"
            );
        }
        Ok(out)
    }
}

impl Drop for Scaler {
    fn drop(&mut self) {
        // SAFETY: allocated in `new` and freed once.
        unsafe { ffi::sws_freeContext(self.context) }
    }
}
