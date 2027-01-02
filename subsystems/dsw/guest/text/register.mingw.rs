//! Tells Windows of the text service, by Windows' own calls for that, and has the apps of a session use it.

use windows::core::{s, w, Error, Result, GUID, PCWSTR};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED,
};
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
use windows::Win32::UI::Input::KeyboardAndMouse::HKL;
use windows::Win32::UI::TextServices::{
    CLSID_TF_CategoryMgr, CLSID_TF_InputProcessorProfiles, ITfCategoryMgr,
    ITfInputProcessorProfileMgr, GUID_TFCAT_DISPLAYATTRIBUTEPROVIDER,
    GUID_TFCAT_TIPCAP_IMMERSIVESUPPORT, GUID_TFCAT_TIPCAP_SYSTRAYSUPPORT,
    GUID_TFCAT_TIPCAP_UIELEMENTENABLED, GUID_TFCAT_TIP_KEYBOARD,
    TF_IPPMF_DONTCARECURRENTINPUTLANGUAGE, TF_IPPMF_ENABLEPROFILE, TF_IPPMF_FORSESSION,
    TF_PROFILETYPE_INPUTPROCESSOR,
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

/// Puts the service among what this user types with in `language`, and first there. Windows uses no other one in a session,
/// even where the system knows it. The two calls are documented, and are in a library that no import names.
fn is_this_users(language: u16) -> Result<()> {
    type Call = unsafe extern "system" fn(PCWSTR, u32) -> i32;
    let text = format!("{language:04x}:{{{SERVICE:?}}}{{{PROFILE:?}}}\0");
    let text: Vec<u16> = text.encode_utf16().collect();
    // SAFETY: both functions have that form, and the text ends with a zero. The library stays.
    unsafe {
        let library = LoadLibraryW(w!("input.dll"))?;
        for name in [s!("InstallLayoutOrTip"), s!("SetDefaultLayoutOrTip")] {
            let call = GetProcAddress(library, name).ok_or_else(Error::from_thread)?;
            let call = std::mem::transmute::<unsafe extern "system" fn() -> isize, Call>(call);
            if call(PCWSTR(text.as_ptr()), 0) == 0 {
                return Err(Error::from_thread());
            }
        }
    }
    Ok(())
}

/// Has every app of this session use the service from now on, for its user alone, in the first of `languages` that it can be
/// used in. They are those that [`add`] was told of.
pub fn use_it(languages: &[u16]) -> std::result::Result<(), String> {
    joins();
    let mut whys = Vec::new();
    for language in languages {
        // Where Windows says no to this one, it may still take the next.
        if let Err(why) = is_this_users(*language) {
            whys.push(format!("{language:04x} is not this user's: {why}"));
        }
        // SAFETY: as above.
        let done = unsafe {
            let profiles: Result<ITfInputProcessorProfileMgr> =
                CoCreateInstance(&CLSID_TF_InputProcessorProfiles, None, CLSCTX_INPROC_SERVER);
            profiles.and_then(|profiles| {
                profiles.ActivateProfile(
                    TF_PROFILETYPE_INPUTPROCESSOR,
                    *language,
                    &SERVICE,
                    &PROFILE,
                    HKL::default(),
                    TF_IPPMF_FORSESSION
                        | TF_IPPMF_ENABLEPROFILE
                        | TF_IPPMF_DONTCARECURRENTINPUTLANGUAGE,
                )
            })
        };
        match done {
            Ok(()) => return Ok(()),
            Err(why) => whys.push(format!("{language:04x} is not used: {why}")),
        }
    }
    Err(whys.join("; "))
}
