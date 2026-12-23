//! The GPU that decodes, and the copy of its pictures into system memory.
use anyhow::{Result, ensure};
use ff::frame;
use ffmpeg_next as ff;

/// One CUDA device for every decoder: each of its own would cost a context and its memory.
pub(super) fn cuda() -> Option<Device> {
    static DEVICE: std::sync::OnceLock<Option<Device>> = std::sync::OnceLock::new();
    *DEVICE.get_or_init(|| {
        let mut device = std::ptr::null_mut();
        // SAFETY: `device` is an out parameter that the call fills, the other arguments are the defaults.
        let made = unsafe {
            ff::ffi::av_hwdevice_ctx_create(
                &mut device,
                ff::ffi::AVHWDeviceType::AV_HWDEVICE_TYPE_CUDA,
                std::ptr::null(),
                std::ptr::null_mut(),
                0,
            )
        };
        (made >= 0).then_some(Device(device))
    })
}

#[derive(Clone, Copy)]
pub(super) struct Device(pub(super) *mut ff::ffi::AVBufferRef);
// SAFETY: a reference counted FFmpeg buffer, never freed, whose counting is atomic.
unsafe impl Send for Device {}
// SAFETY: as above.
unsafe impl Sync for Device {}

/// Memory for pictures copied off the GPU, used again and again like a decoder's own. A fresh buffer
/// for every picture made the conversions that read it run at uneven speed: a 4K export at 1.2x to 1.9x.
pub(super) struct Pool {
    pool: *mut ff::ffi::AVBufferPool,
    size: usize,
}

impl Drop for Pool {
    fn drop(&mut self) {
        // Buffers still in use are freed when they come back.
        // SAFETY: the pool was made by `av_buffer_pool_init` and is uninitialised once, here.
        unsafe { ff::ffi::av_buffer_pool_uninit(&mut self.pool) }
    }
}

/// A picture in GPU memory copied into system memory, in the format it was decoded in (NV12 or P010).
pub(super) fn download(pool: &mut Option<Pool>, gpu: &frame::Video) -> Result<frame::Video> {
    let mut out = frame::Video::empty();
    // SAFETY: `gpu` is a decoded picture in GPU memory, so its `hw_frames_ctx` is set and holds an
    // `AVHWFramesContext`. `out` is empty and owns what is put in it: a buffer from the pool, whose reference
    // `out` frees, filled with a layout of that size.
    unsafe {
        let frames = (*(*gpu.as_ptr()).hw_frames_ctx).data as *const ff::ffi::AVHWFramesContext;
        let format = (*frames).sw_format;
        let (w, h) = (gpu.width() as i32, gpu.height() as i32);
        let size = ff::ffi::av_image_get_buffer_size(format, w, h, 64);
        ensure!(size > 0, "GPU picture of unknown size");
        let size = size as usize;
        if pool.as_ref().is_none_or(|p| p.size != size) {
            *pool = Some(Pool {
                pool: ff::ffi::av_buffer_pool_init(size, None),
                size,
            });
        }
        let buffer = ff::ffi::av_buffer_pool_get(pool.as_ref().unwrap().pool);
        ensure!(!buffer.is_null(), "out of memory");
        let f = out.as_mut_ptr();
        (*f).buf[0] = buffer;
        let filled = ff::ffi::av_image_fill_arrays(
            (*f).data.as_mut_ptr(),
            (*f).linesize.as_mut_ptr(),
            (*buffer).data,
            format,
            w,
            h,
            64,
        );
        ensure!(filled >= 0, "GPU copy failed");
        ((*f).format, (*f).width, (*f).height) = (format as i32, w, h);
        ensure!(
            ff::ffi::av_hwframe_transfer_data(f, gpu.as_ptr(), 0) >= 0,
            "GPU copy failed"
        );
        ensure!(ff::ffi::av_frame_copy_props(f, gpu.as_ptr()) >= 0, "GPU copy failed");
    }
    Ok(out)
}
