//! The GPU that decodes, and the copy of its pictures into system memory.
use crate::pool::Pool;
use crate::vulkan::device;
use anyhow::{Result, ensure};
use ff::frame;
use ffmpeg_next as ff;

/// One CUDA device for every decoder: each of its own would cost a context and its memory.
pub(super) fn cuda() -> Option<Device> {
    static DEVICE: std::sync::OnceLock<Option<Device>> = std::sync::OnceLock::new();
    *DEVICE.get_or_init(|| device(ff::ffi::AVHWDeviceType::AV_HWDEVICE_TYPE_CUDA).map(Device))
}

#[derive(Clone, Copy)]
pub(super) struct Device(pub(super) *mut ff::ffi::AVBufferRef);
// SAFETY: a reference counted FFmpeg buffer, never freed, whose counting is atomic.
unsafe impl Send for Device {}
// SAFETY: as above.
unsafe impl Sync for Device {}

/// A picture in GPU memory copied into system memory, in the format it was decoded in (NV12 or P010).
pub(super) fn download(pool: &mut Option<Pool>, gpu: &frame::Video) -> Result<frame::Video> {
    // SAFETY: `gpu` is a decoded picture in GPU memory, so its `hw_frames_ctx` is set and holds an
    // `AVHWFramesContext`, of which one field is read.
    let format = unsafe { (*((*(*gpu.as_ptr()).hw_frames_ctx).data as *const ff::ffi::AVHWFramesContext)).sw_format };
    let mut out = Pool::picture(pool, format.into(), (gpu.width(), gpu.height()))?;
    // SAFETY: both are allocated frames of the same size, and `out` is of the format the pictures are copied in.
    unsafe {
        let f = out.as_mut_ptr();
        ensure!(
            ff::ffi::av_hwframe_transfer_data(f, gpu.as_ptr(), 0) >= 0,
            "GPU copy failed"
        );
        ensure!(ff::ffi::av_frame_copy_props(f, gpu.as_ptr()) >= 0, "GPU copy failed");
    }
    Ok(out)
}
