//! Tells Windows of the text service, by Windows' own calls for that, and has the apps of a session use it.

use windows::core::{Result, GUID};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetKeyboardLayout, HKL};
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

/// The language that this thread's keyboard is of.
pub fn language() -> u16 {
    // SAFETY: a question about this thread.
    unsafe { GetKeyboardLayout(0).0 as usize as u16 }
}

/// Has every app of this session use the service from now on, for its user alone.
pub fn use_it(language: u16) -> Result<()> {
    joins();
    // SAFETY: as above.
    unsafe {
        let profiles: ITfInputProcessorProfileMgr =
            CoCreateInstance(&CLSID_TF_InputProcessorProfiles, None, CLSCTX_INPROC_SERVER)?;
        profiles.ActivateProfile(
            TF_PROFILETYPE_INPUTPROCESSOR,
            language,
            &SERVICE,
            &PROFILE,
            HKL::default(),
            TF_IPPMF_FORSESSION | TF_IPPMF_ENABLEPROFILE | TF_IPPMF_DONTCARECURRENTINPUTLANGUAGE,
        )
    }
}
