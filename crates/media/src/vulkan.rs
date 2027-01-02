//! The GPU's ProRes encoder reads frames from Vulkan memory.
use anyhow::{Context as _, Result, ensure};
use ff::{ffi, frame, util::format::Pixel};
use ffmpeg_next as ff;
use std::ffi::{c_char, c_void};
use std::sync::{Mutex, PoisonError};

#[derive(Clone, Copy)]
pub(crate) struct Device(pub(crate) *mut ffi::AVBufferRef);
// SAFETY: a reference counted FFmpeg buffer, never freed, whose counting is atomic.
unsafe impl Send for Device {}
// SAFETY: as above.
unsafe impl Sync for Device {}

/// A new device of a kind, which is never taken down, or why there is none.
pub(crate) fn device(kind: ffi::AVHWDeviceType) -> Result<Device, ff::Error> {
    let mut device = std::ptr::null_mut();
    // SAFETY: `device` is an out parameter that the call fills, the other arguments are the defaults.
    let made = unsafe { ffi::av_hwdevice_ctx_create(&mut device, kind, std::ptr::null(), std::ptr::null_mut(), 0) };
    done(made).map(|()| Device(device))
}

/// A reference to a Vulkan device that nothing else uses. None where NVIDIA's driver gives no CUDA: driver 610.88 then
/// crashes making the device FFmpeg asks it for, also in the ffmpeg command.
///
/// Devices are kept and used again. NVIDIA's driver (621.47) starts threads for each, and taking one down may free what
/// a thread works with before the thread has begun: it reads whether the thread ended from memory it never cleared. The
/// program then ends in `nvoglv64.dll`.
fn vulkan() -> Option<*mut ffi::AVBufferRef> {
    static KEPT: Mutex<Vec<Device>> = Mutex::new(Vec::new());
    if crate::video::cuda_refused() {
        return None;
    }
    let mut kept = KEPT.lock().unwrap_or_else(PoisonError::into_inner);
    // SAFETY: the devices are live. One with no reference but ours is used by nobody, nor will be while we hold the lock.
    let idle = |d: &&Device| unsafe { ffi::av_buffer_get_ref_count(d.0) == 1 && !lost(d.0) };
    let found = kept.iter().find(idle).copied();
    let device = match found {
        Some(device) => device,
        None => {
            let made = device(ffi::AVHWDeviceType::AV_HWDEVICE_TYPE_VULKAN).ok()?;
            kept.push(made);
            made
        }
    };
    // SAFETY: a live buffer; a new reference to it is counted atomically.
    let shared = unsafe { ffi::av_buffer_ref(device.0) };
    (!shared.is_null()).then_some(shared)
}

/// Whether the device stopped working for good (`VK_ERROR_DEVICE_LOST`), or cannot say.
///
/// # Safety
/// `device` is a live Vulkan device of `av_hwdevice_ctx_create` that nothing else uses meanwhile.
unsafe fn lost(device: *mut ffi::AVBufferRef) -> bool {
    // SAFETY: as in `properties`. The function may not run beside another use of the device's queues, and there is none.
    unsafe {
        let context = (*device).data as *const ffi::AVHWDeviceContext;
        let vulkan = &*((*context).hwctx as *const VulkanContext);
        let Some(found) = (vulkan.get_proc_addr)(vulkan.instance, c"vkDeviceWaitIdle".as_ptr()) else {
            return true;
        };
        let wait: unsafe extern "system" fn(*mut c_void) -> i32 = std::mem::transmute(found);
        wait(vulkan.device) != 0
    }
}

/// Whether there is a GPU to make pictures on with Vulkan. A driver that draws on the processor (Mesa's
/// llvmpipe) does not count: FFmpeg's ProRes encoder crashes on it.
pub(crate) fn available() -> bool {
    static AVAILABLE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *AVAILABLE.get_or_init(|| {
        vulkan().is_some_and(|mut device| {
            // SAFETY: `device` is a live Vulkan device.
            let gpu = unsafe { properties(device) }.is_none_or(|p| !p.on_processor());
            // SAFETY: our reference, given up once.
            unsafe { ffi::av_buffer_unref(&mut device) };
            gpu
        })
    })
}

/// The first fields of FFmpeg's `AVVulkanDeviceContext`, whose header is not among the bindings.
#[repr(C)]
struct VulkanContext {
    alloc: *const c_void,
    get_proc_addr: unsafe extern "system" fn(*mut c_void, *const c_char) -> Option<unsafe extern "system" fn()>,
    instance: *mut c_void,
    physical_device: *mut c_void,
    device: *mut c_void,
}

/// Room for `VkPhysicalDeviceProperties` (824 bytes), of which the fifth word is the type of the device.
#[repr(C, align(8))]
struct Properties([u32; 256]);

const VK_PHYSICAL_DEVICE_TYPE_CPU: u32 = 4;

/// None where the driver has no function to ask.
///
/// # Safety
/// `device` is a live Vulkan device of `av_hwdevice_ctx_create`.
unsafe fn properties(device: *mut ffi::AVBufferRef) -> Option<Properties> {
    // SAFETY: the data of such a buffer is an `AVHWDeviceContext`, whose `hwctx` starts as `VulkanContext` does.
    // The function asked for by name has the signature it is cast to, and writes no more than `Properties` holds.
    unsafe {
        let context = (*device).data as *const ffi::AVHWDeviceContext;
        let vulkan = &*((*context).hwctx as *const VulkanContext);
        let found = (vulkan.get_proc_addr)(vulkan.instance, c"vkGetPhysicalDeviceProperties".as_ptr())?;
        let get: unsafe extern "system" fn(*mut c_void, *mut Properties) = std::mem::transmute(found);
        let mut properties = Properties([0; 256]);
        get(vulkan.physical_device, &mut properties);
        Some(properties)
    }
}

impl Properties {
    fn on_processor(&self) -> bool {
        self.0[4] == VK_PHYSICAL_DEVICE_TYPE_CPU
    }

    /// `deviceName`: 256 bytes from the sixth word on, after four version and id words and the device type.
    fn name(&self) -> String {
        let bytes: Vec<u8> = self.0[5..][..64].iter().flat_map(|word| word.to_ne_bytes()).collect();
        let end = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
        String::from_utf8_lossy(&bytes[..end]).into_owned()
    }
}

/// What the Vulkan driver calls the GPU, for the encoder log. None where there is no device.
pub(crate) fn name() -> Option<String> {
    static NAME: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
    NAME.get_or_init(|| {
        let mut device = vulkan()?;
        // SAFETY: `device` is a live Vulkan device.
        let found = unsafe { properties(device) }.map(|p| p.name());
        // SAFETY: our reference, given up once.
        unsafe { ffi::av_buffer_unref(&mut device) };
        found
    })
    .clone()
}

/// The pool of Vulkan pictures of one size that an encoder reads from, and where system memory is copied to.
pub(crate) struct Frames(*mut ffi::AVBufferRef);

// SAFETY: owned here alone; the counting of the buffer is atomic.
unsafe impl Send for Frames {}

impl Frames {
    /// Allocates a frame pool with the given size and software pixel format, on a device of its own: two exports
    /// encoding on one lose it (`VK_ERROR_DEVICE_LOST`), and a lost device never comes back.
    pub fn new(size: (u32, u32), sw_format: Pixel) -> Result<Self> {
        let mut device = vulkan().ok_or_else(|| anyhow::anyhow!("no Vulkan device"))?;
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

#[cfg(test)]
#[path = "tests/vulkan.rs"]
mod tests;
