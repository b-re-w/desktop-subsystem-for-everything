//! Tells Windows of the text service, by Windows' own calls for that, and has the apps of a session use it.

use std::ffi::c_void;

use windows::core::{s, w, Error, Result, GUID, PCWSTR};
use windows::Win32::Foundation::{SetLastError, HWND, LPARAM, WIN32_ERROR, WPARAM};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED,
};
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetKeyboardLayout, HKL};
use windows::Win32::UI::TextServices::{
    CLSID_TF_CategoryMgr, CLSID_TF_InputProcessorProfiles, CLSID_TF_ThreadMgr, ITfCategoryMgr,
    ITfInputProcessorProfileMgr, ITfThreadMgr, GUID_TFCAT_DISPLAYATTRIBUTEPROVIDER,
    GUID_TFCAT_TIPCAP_IMMERSIVESUPPORT, GUID_TFCAT_TIPCAP_SYSTRAYSUPPORT,
    GUID_TFCAT_TIPCAP_UIELEMENTENABLED, GUID_TFCAT_TIP_KEYBOARD, TF_INPUTPROCESSORPROFILE,
    TF_IPPMF_DONTCARECURRENTINPUTLANGUAGE, TF_IPPMF_ENABLEPROFILE, TF_IPPMF_FORSESSION,
    TF_PROFILETYPE_INPUTPROCESSOR,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetWindowThreadProcessId, PostMessageW, WM_INPUTLANGCHANGEREQUEST,
};

/// The service, as Windows knows it. The settings of a new guest say where its file is.
pub const SERVICE: GUID = GUID::from_u128(0x3d7c4a0e_51b6_4c1f_8f5a_92e0c6d1b7f3);
/// The one way to type that it has.
const PROFILE: GUID = GUID::from_u128(0xa2e95f18_0c4d_4b67_b1d3_7f6a84c2e509);

fn joins() {
    // SAFETY: takes nothing. A thread that is in another apartment already stays there, which does as well.
    let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
}

/// Tells Windows that there is this service, for `languages`. Only the system itself may.
pub fn add(languages: &[u16]) -> Result<()> {
    joins();
    let name: Vec<u16> = "DSW".encode_utf16().collect();
    // SAFETY: Windows' own objects, on this thread, and texts of the lengths that they have.
    unsafe {
        let profiles: ITfInputProcessorProfileMgr =
            CoCreateInstance(&CLSID_TF_InputProcessorProfiles, None, CLSCTX_INPROC_SERVER)?;
        for language in languages {
            profiles.RegisterProfile(
                &SERVICE,
                *language,
                &PROFILE,
                &name,
                &[],
                0,
                HKL::default(),
                0,
                true,
                0,
            )?;
        }
        let kinds: ITfCategoryMgr =
            CoCreateInstance(&CLSID_TF_CategoryMgr, None, CLSCTX_INPROC_SERVER)?;
        for kind in [
            GUID_TFCAT_TIP_KEYBOARD,
            GUID_TFCAT_DISPLAYATTRIBUTEPROVIDER,
            GUID_TFCAT_TIPCAP_IMMERSIVESUPPORT,
            GUID_TFCAT_TIPCAP_SYSTRAYSUPPORT,
            GUID_TFCAT_TIPCAP_UIELEMENTENABLED,
        ] {
            kinds.RegisterCategory(&SERVICE, &kind, &SERVICE)?;
        }
    }
    Ok(())
}

/// How one step went, for whoever reads why the text does not come: what was asked, with what, and Windows' answer.
fn step<T>(steps: &mut Vec<String>, what: String, done: &Result<T>) -> bool {
    let answer = match done {
        Ok(_) => "yes".to_owned(),
        Err(why) => format!("{:#010x}", why.code().0),
    };
    steps.push(format!("{what}: {answer}"));
    done.is_ok()
}

/// How the service stands among the input methods, as Windows says it.
fn stands(steps: &mut Vec<String>, profiles: &ITfInputProcessorProfileMgr, language: u16) -> bool {
    let (mut own, mut active) = (
        TF_INPUTPROCESSORPROFILE::default(),
        TF_INPUTPROCESSORPROFILE::default(),
    );
    // SAFETY: Windows' own object, and room for what it says.
    let (asked, asked_active) = unsafe {
        (
            profiles.GetProfile(
                TF_PROFILETYPE_INPUTPROCESSOR,
                language,
                &SERVICE,
                &PROFILE,
                HKL::default(),
                &mut own,
            ),
            profiles.GetActiveProfile(&GUID_TFCAT_TIP_KEYBOARD, &mut active),
        )
    };
    if step(steps, format!("GetProfile({language:#06x})"), &asked) {
        // The lowest bit is that it is active, and the next that it is enabled.
        steps.push(format!("its flags are {:#x}", own.dwFlags));
    }
    if step(steps, "GetActiveProfile".to_owned(), &asked_active) {
        steps.push(format!(
            "the active one is {:?} for {:#06x}",
            active.clsid, active.langid
        ));
    }
    asked_active.is_ok() && active.clsid == SERVICE
}

/// Has every app of this session that begins from now on use the service, for its user alone, in the first of `languages`
/// that it can be used in. They are those that [`add`] was told of. Whether it is so, and how each step went.
///
/// An app takes the user's default as it begins, so nothing may begin before this. The apps that are there already change
/// only where Windows lets one program activate a service for all of a session.
pub fn use_it(languages: &[u16]) -> (bool, Vec<String>) {
    type Call = unsafe extern "system" fn(PCWSTR, u32) -> i32;
    joins();
    let mut steps = Vec::new();
    // SAFETY: a name that ends with a zero. The library stays, and is Windows' own.
    let library = unsafe { LoadLibraryW(w!("input.dll")) };
    step(&mut steps, "LoadLibrary(input.dll)".to_owned(), &library);
    // SAFETY: Windows' own object, on this thread.
    let profiles: Result<ITfInputProcessorProfileMgr> =
        unsafe { CoCreateInstance(&CLSID_TF_InputProcessorProfiles, None, CLSCTX_INPROC_SERVER) };
    step(&mut steps, "the input methods".to_owned(), &profiles);
    let (Ok(library), Ok(profiles)) = (library, profiles) else {
        return (false, steps);
    };
    for language in languages {
        // As the documentation writes it, for both calls.
        let text = format!("{language:#06x}:{{{SERVICE:?}}}{{{PROFILE:?}}}");
        let units: Vec<u16> = text.encode_utf16().chain([0]).collect();
        let mut is_default = true;
        for (name, called) in [
            (s!("InstallLayoutOrTip"), "InstallLayoutOrTip"),
            (s!("SetDefaultLayoutOrTip"), "SetDefaultLayoutOrTip"),
        ] {
            // SAFETY: both functions have that form, and the text ends with a zero.
            let done = unsafe {
                match GetProcAddress(library, name) {
                    None => Err(Error::from_thread()),
                    Some(call) => {
                        let call =
                            std::mem::transmute::<unsafe extern "system" fn() -> isize, Call>(call);
                        SetLastError(WIN32_ERROR(0));
                        match call(PCWSTR(units.as_ptr()), 0) {
                            0 => Err(Error::from_thread()),
                            _ => Ok(()),
                        }
                    }
                }
            };
            is_default &= step(&mut steps, format!("{called}({text}, 0)"), &done);
        }
        let activates = |flags| {
            // SAFETY: as above.
            unsafe {
                profiles.ActivateProfile(
                    TF_PROFILETYPE_INPUTPROCESSOR,
                    *language,
                    &SERVICE,
                    &PROFILE,
                    HKL::default(),
                    flags,
                )
            }
        };
        let all =
            TF_IPPMF_FORSESSION | TF_IPPMF_ENABLEPROFILE | TF_IPPMF_DONTCARECURRENTINPUTLANGUAGE;
        let called = format!("ActivateProfile({language:#06x}, {all:#x})");
        let mut is_active = step(&mut steps, called.clone(), &activates(all));
        if !is_active {
            // A thread that uses no text services yet may be refused what one that does is given.
            // SAFETY: Windows' own object, on this thread, which is let go of below.
            let manager: Result<ITfThreadMgr> =
                unsafe { CoCreateInstance(&CLSID_TF_ThreadMgr, None, CLSCTX_INPROC_SERVER) };
            // SAFETY: as above.
            let begun = manager.and_then(|manager| unsafe {
                manager.Activate()?;
                Ok(manager)
            });
            step(
                &mut steps,
                "the text services of this thread".to_owned(),
                &begun,
            );
            if let Ok(manager) = begun {
                is_active = step(&mut steps, format!("{called} again"), &activates(all));
                // SAFETY: it was begun above.
                let _ = unsafe { manager.Deactivate() };
            }
        }
        let is_first = stands(&mut steps, &profiles, *language);
        if is_default || is_active || is_first {
            return (true, steps);
        }
    }
    (false, steps)
}

/// Has the app of `window`, which is in front, use the service and show what is composed. Windows gives the service to no app
/// that is the first of a session, and an app of the older way (IMM32) that has it from its beginning shows nothing of what is
/// composed. Both are well once the service is made the user's anew while the app is there, and the app is asked to type in
/// its language from now on, which stays as it is. The service in it begins anew with that.
pub fn reach(window: usize, languages: &[u16]) {
    use_it(languages);
    let window = HWND(window as *mut c_void);
    // SAFETY: a question about a window that may be gone, and a message of numbers to it.
    let _ = unsafe {
        let layout = GetKeyboardLayout(GetWindowThreadProcessId(window, None));
        let asks = WM_INPUTLANGCHANGEREQUEST;
        PostMessageW(Some(window), asks, WPARAM(0), LPARAM(layout.0 as isize))
    };
}
