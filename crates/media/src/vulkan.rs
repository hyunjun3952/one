//! The GPU's ProRes encoder reads frames from Vulkan memory.
use anyhow::{Context as _, Result, ensure};
use ff::{ffi, frame, util::format::Pixel};
use ffmpeg_next as ff;

/// A new device of a kind, or None where there is none.
pub(crate) fn device(kind: ffi::AVHWDeviceType) -> Option<*mut ffi::AVBufferRef> {
    let mut device = std::ptr::null_mut();
    // SAFETY: `device` is an out parameter that the call fills, the other arguments are the defaults.
    let made = unsafe { ffi::av_hwdevice_ctx_create(&mut device, kind, std::ptr::null(), std::ptr::null_mut(), 0) };
    (made >= 0).then_some(device)
}

const VULKAN: ffi::AVHWDeviceType = ffi::AVHWDeviceType::AV_HWDEVICE_TYPE_VULKAN;

/// Whether there is a Vulkan device to make pictures on.
pub(crate) fn available() -> bool {
    static AVAILABLE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *AVAILABLE.get_or_init(|| {
        device(VULKAN).is_some_and(|mut device| {
            // SAFETY: the only reference to the device just made.
            unsafe { ffi::av_buffer_unref(&mut device) };
            true
        })
    })
}

/// The pool of Vulkan pictures of one size that an encoder reads from, and where system memory is copied to.
pub(crate) struct Frames(*mut ffi::AVBufferRef);

// SAFETY: owned here alone; the counting of the buffer is atomic.
unsafe impl Send for Frames {}

impl Frames {
    /// Allocates a frame pool with the given size and software pixel format, on a device of its own: two exports
    /// encoding on one lose it (`VK_ERROR_DEVICE_LOST`), and a lost device never comes back.
    pub fn new(size: (u32, u32), sw_format: Pixel) -> Result<Self> {
        let mut device = device(VULKAN).ok_or_else(|| anyhow::anyhow!("no Vulkan device"))?;
        // SAFETY: `device` is our reference to a live device, given up once the frames context holds its own. The
        // frames context is fresh, filled in before it is initialised, and freed here if that fails or by `Drop`
        // otherwise.
        unsafe {
            let mut frames = ffi::av_hwframe_ctx_alloc(device);
            ffi::av_buffer_unref(&mut device);
            ensure!(!frames.is_null(), "no memory for Vulkan pictures");
            let context = (*frames).data as *mut ffi::AVHWFramesContext;
            (*context).format = ffi::AVPixelFormat::AV_PIX_FMT_VULKAN;
            (*context).sw_format = sw_format.into();
            (*context).width = size.0 as i32;
            (*context).height = size.1 as i32;
            let started = ffi::av_hwframe_ctx_init(frames);
            if started < 0 {
                ffi::av_buffer_unref(&mut frames);
                anyhow::bail!("Vulkan pictures of {}x{} did not start", size.0, size.1);
            }
            Ok(Self(frames))
        }
    }

    /// A new reference for an encoder to hold.
    pub fn share(&self) -> *mut ffi::AVBufferRef {
        // SAFETY: `self.0` is a live buffer; a new reference to it is counted atomically.
        unsafe { ffi::av_buffer_ref(self.0) }
    }

    /// `picture` copied to the GPU, with its time and the rest it carried.
    pub fn upload(&self, picture: &frame::Video) -> Result<frame::Video> {
        let mut out = frame::Video::empty();
        // SAFETY: `out` is an empty frame of our own that gets a buffer of the pool; `picture` is an allocated
        // frame, which is only read.
        unsafe {
            let f = out.as_mut_ptr();
            done(ffi::av_hwframe_get_buffer(self.0, f, 0)).context("no Vulkan picture to copy to")?;
            done(ffi::av_hwframe_transfer_data(f, picture.as_ptr(), 0)).context("the copy to the GPU failed")?;
            done(ffi::av_frame_copy_props(f, picture.as_ptr())).context("the copy to the GPU failed")?;
        }
        Ok(out)
    }
}

/// What FFmpeg says of a call by its number.
fn done(code: i32) -> Result<(), ff::Error> {
    if code < 0 { Err(code.into()) } else { Ok(()) }
}

impl Drop for Frames {
    fn drop(&mut self) {
        // SAFETY: this reference is dropped once, here.
        unsafe { ffi::av_buffer_unref(&mut self.0) }
    }
}
