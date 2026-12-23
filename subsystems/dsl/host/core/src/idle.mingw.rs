//! Windows says when the user of a session is no longer there, as it does for the screen.

use std::ffi::c_void;

use windows_sys::Win32::System::Power::{
    PowerSettingRegisterNotification, PowerUserInactive, DEVICE_NOTIFY_SUBSCRIBE_PARAMETERS,
    POWERBROADCAST_SETTING,
};
use windows_sys::Win32::System::SystemServices::GUID_SESSION_USER_PRESENCE;
use windows_sys::Win32::UI::WindowsAndMessaging::{DEVICE_NOTIFY_CALLBACK, PBT_POWERSETTINGCHANGE};

type Change = Box<dyn Fn(bool) + Send + Sync>;

unsafe extern "system" fn changed(
    context: *const c_void,
    kind: u32,
    setting: *const c_void,
) -> u32 {
    if kind != PBT_POWERSETTINGCHANGE || setting.is_null() {
        return 0;
    }
    let setting = setting.cast::<POWERBROADCAST_SETTING>();
    // SAFETY: Windows gives the setting that was asked for, whose value has four bytes, and the
    // context lasts as long as the process.
    let (change, value) = unsafe {
        let value = std::ptr::addr_of!((*setting).Data).cast::<i32>();
        (&*context.cast::<Change>(), value.read_unaligned())
    };
    // A panic must not cross into Windows.
    let change = std::panic::AssertUnwindSafe(|| change(value == PowerUserInactive));
    let _ = std::panic::catch_unwind(change);
    0
}

/// Windows calls back at once with how it is now.
pub fn listen(change: impl Fn(bool) + Send + Sync + 'static) -> Result<(), String> {
    let change: Change = Box::new(change);
    let parameters = Box::leak(Box::new(DEVICE_NOTIFY_SUBSCRIBE_PARAMETERS {
        Callback: Some(changed),
        Context: Box::into_raw(Box::new(change)).cast(),
    }));
    let mut handle = std::ptr::null_mut();
    // SAFETY: the parameters and their context are never freed, and the registration lasts as
    // long as the process.
    let error = unsafe {
        PowerSettingRegisterNotification(
            &GUID_SESSION_USER_PRESENCE,
            DEVICE_NOTIFY_CALLBACK,
            std::ptr::from_mut(parameters).cast(),
            &mut handle,
        )
    };
    match error {
        0 => Ok(()),
        error => Err(std::io::Error::from_raw_os_error(error as i32).to_string()),
    }
}
