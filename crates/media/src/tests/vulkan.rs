use super::*;

/// Taking a device down ended the program now and then, inside NVIDIA's driver.
#[test]
#[cfg_attr(not(feature = "gpu-tests"), ignore = "requires gpu-tests")]
fn a_vulkan_device_is_kept_when_its_user_is_done_and_has_one_user_at_a_time() {
    crate::init().unwrap();
    let mut devices = [vulkan().unwrap(), vulkan().unwrap()];
    // SAFETY: two references of our own to live devices, given up once.
    unsafe {
        assert_ne!((*devices[0]).data, (*devices[1]).data);
        for device in &mut devices {
            assert_eq!(ffi::av_buffer_get_ref_count(*device), 2, "ours and the one that stays");
            ffi::av_buffer_unref(device);
        }
    }
}
