//! The GPU that decodes, and the copy of its pictures into system memory.
use crate::pool::Pool;
use crate::vulkan::device;
use anyhow::{Result, ensure};
use ff::frame;
use ffmpeg_next as ff;

/// One CUDA device for every decoder and encoder: each of its own would cost a context and its memory.
fn made() -> Result<Device, ff::Error> {
    static DEVICE: std::sync::OnceLock<Result<Device, ff::Error>> = std::sync::OnceLock::new();
    *DEVICE.get_or_init(|| device(ff::ffi::AVHWDeviceType::AV_HWDEVICE_TYPE_CUDA).map(Device))
}

pub(super) fn cuda() -> Option<Device> {
    made().ok()
}

/// Whether NVIDIA's driver is there and gives no CUDA, as with `CUDA_VISIBLE_DEVICES=-1`. Without the driver the error
/// is another.
pub(crate) fn cuda_refused() -> bool {
    made().is_err_and(|e| e == ff::Error::External)
}

/// Has NVENC work on the device that decodes: a CUDA context of its own takes some 150 MB more.
// shortcut: only on that card, another encoder is taken when it has no NVENC. When PCs with two NVIDIA cards matter.
pub(crate) fn share_cuda(encoder: &mut ff::encoder::video::Video) {
    if let Some(device) = cuda() {
        // SAFETY: `device` is a live buffer that is never freed. The encoder, not open yet, takes a reference of its own.
        unsafe { (*encoder.as_mut_ptr()).hw_device_ctx = ff::ffi::av_buffer_ref(device.0) };
    }
}

#[derive(Clone, Copy)]
pub(super) struct Device(pub(super) *mut ff::ffi::AVBufferRef);
// SAFETY: a reference counted FFmpeg buffer, never freed, whose counting is atomic.
unsafe impl Send for Device {}
// SAFETY: as above.
unsafe impl Sync for Device {}

/// Takes the format of pictures on the GPU, and once that failed (10-bit H.264) none. FFmpeg would go on by itself to
/// CUDA arrays, 24 pictures of them before it asks whether the GPU can (600 MB in 4K), and then to the processor without
/// threads. `opaque` says so to `Demux::decode`, as the error that comes of it may be any.
pub(super) unsafe extern "C" fn only_cuda(
    context: *mut ff::ffi::AVCodecContext,
    mut formats: *const ff::ffi::AVPixelFormat,
) -> ff::ffi::AVPixelFormat {
    use ff::ffi::AVPixelFormat::{AV_PIX_FMT_CUDA, AV_PIX_FMT_NONE};
    // SAFETY: called by the decoder with its context and a list that ends in `AV_PIX_FMT_NONE`.
    unsafe {
        while *formats != AV_PIX_FMT_NONE {
            if *formats == AV_PIX_FMT_CUDA {
                (*context).opaque = std::ptr::null_mut();
                return AV_PIX_FMT_CUDA;
            }
            formats = formats.add(1);
        }
        (*context).opaque = context.cast();
    }
    AV_PIX_FMT_NONE
}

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
