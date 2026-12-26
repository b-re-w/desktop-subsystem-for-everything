//! The dialog for an app that cannot run in the sandbox, and the one for what failed where no
//! terminal shows it.

use std::ptr::null_mut;

use dsw_host_core::notice::Notice;
use windows_sys::core::{s, w, BOOL, HRESULT};
use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
use windows_sys::Win32::UI::Controls::{
    TASKDIALOGCONFIG, TASKDIALOG_BUTTON, TDF_ALLOW_DIALOG_CANCELLATION, TD_WARNING_ICON,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONERROR, MB_OK};

use crate::wide;

/// What the dialog answers for the button that opens the app in DSW, and for the other.
const OPEN: i32 = 100;
const CLOSE: i32 = 101;

/// What a program of ours ends with for an app that cannot run in the sandbox.
const CANNOT_RUN: u32 = 3;

/// What to end with after the notice.
pub fn cannot_run(open_in_dsw: bool) -> Result<u32, String> {
    if open_in_dsw {
        return Err(
            "the part of DSW that runs apps on a kernel of its own is not in this build yet"
                .to_owned(),
        );
    }
    Ok(CANNOT_RUN)
}

/// Says `why` something failed.
pub fn tell(why: &str) {
    let why = wide(why);
    // SAFETY: both texts end with a zero.
    unsafe { MessageBoxW(null_mut(), why.as_ptr(), w!("DSW"), MB_OK | MB_ICONERROR) };
}

/// Shows `notice` and waits for the user. `true` when they chose to open the app in DSW.
pub fn show(notice: &Notice) -> Result<bool, String> {
    type Dialog = unsafe extern "system" fn(
        *const TASKDIALOGCONFIG,
        *mut i32,
        *mut i32,
        *mut BOOL,
    ) -> HRESULT;
    // SAFETY: a library of the system's. Only its sixth version has the function, which `dsw`
    // asks for in its manifest; a program that does not is told below.
    let dialog: Dialog = unsafe {
        let library = LoadLibraryW(w!("comctl32.dll"));
        match GetProcAddress(library, s!("TaskDialogIndirect")) {
            Some(dialog) => {
                std::mem::transmute::<unsafe extern "system" fn() -> isize, Dialog>(dialog)
            }
            None => return Err(format!("{}. {}", notice.heading, notice.body)),
        }
    };
    let (title, heading, body) = (wide("DSW"), wide(&notice.heading), wide(notice.body));
    let (open, close) = (wide(notice.open_in_dsw), wide(notice.close));
    let buttons = [(OPEN, &open), (CLOSE, &close)].map(|(id, text)| TASKDIALOG_BUTTON {
        nButtonID: id,
        pszButtonText: text.as_ptr(),
    });
    let mut asked = TASKDIALOGCONFIG {
        cbSize: size_of::<TASKDIALOGCONFIG>() as u32,
        dwFlags: TDF_ALLOW_DIALOG_CANCELLATION,
        pszWindowTitle: title.as_ptr(),
        pszMainInstruction: heading.as_ptr(),
        pszContent: body.as_ptr(),
        cButtons: buttons.len() as u32,
        pButtons: buttons.as_ptr(),
        nDefaultButton: OPEN,
        ..TASKDIALOGCONFIG::default()
    };
    asked.Anonymous1.pszMainIcon = TD_WARNING_ICON;
    let mut chosen = 0;
    // SAFETY: every text ends with a zero and outlives the dialog.
    let shown = unsafe { dialog(&asked, &mut chosen, null_mut(), null_mut()) };
    if shown < 0 {
        let why = std::io::Error::from_raw_os_error(shown);
        return Err(format!("{}. {} ({why})", notice.heading, notice.body));
    }
    Ok(chosen == OPEN)
}
