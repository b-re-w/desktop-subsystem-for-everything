//! The files that tell of parts, as their maker packs them: only what is different from a text that all of them
//! are like. Every program may use the way of packing (MSDelta), and the common text is kept in the library of
//! the system that reads them.

use dsw_nt::pe::Image;

/// What a packed one begins with.
const PACKED: &[u8] = b"DCM\x01";

/// The text that all of them are like, out of the library `unpacker`.
pub fn common(unpacker: &[u8]) -> Result<Vec<u8>, String> {
    /// The kind it is kept under.
    const COMMON: u32 = 614;
    // It is only looked into, so it may be of whichever processor.
    let image = Image::of_any(unpacker)?;
    let bytes = image.laid_out();
    let found = image.resource(&bytes, COMMON);
    let found = found.ok_or("the system's library does not have what its files are like")?;
    Ok(found.to_vec())
}

/// The text of `file`.
pub fn text(common: &[u8], file: Vec<u8>) -> Result<String, String> {
    let bytes = match file.strip_prefix(PACKED) {
        Some(different) => apply(common, different)?,
        None => file,
    };
    let text = String::from_utf8(bytes).map_err(|_| "it is no text")?;
    Ok(match text.strip_prefix('\u{FEFF}') {
        Some(rest) => rest.to_owned(),
        None => text,
    })
}

#[cfg(windows)]
fn apply(common: &[u8], different: &[u8]) -> Result<Vec<u8>, String> {
    use windows_sys::Win32::System::ApplicationInstallationAndServicing::{
        ApplyDeltaB, DeltaFree, DELTA_INPUT, DELTA_INPUT_0, DELTA_OUTPUT,
    };
    let given = |bytes: &[u8]| DELTA_INPUT {
        Anonymous: DELTA_INPUT_0 {
            lpcStart: bytes.as_ptr().cast(),
        },
        uSize: bytes.len(),
        Editable: 0,
    };
    let mut made = DELTA_OUTPUT::default();
    // SAFETY: both are only read, for as long as they are said to be, and there is room for the answer.
    let done = unsafe { ApplyDeltaB(0, given(common), given(different), &mut made) };
    if done == 0 {
        let why = std::io::Error::last_os_error();
        return Err(format!("it cannot be unpacked: {why}"));
    }
    if made.lpStart.is_null() {
        return Ok(Vec::new());
    }
    // SAFETY: it says how long what it made is, which is there until it is given back.
    let bytes = unsafe { std::slice::from_raw_parts(made.lpStart.cast(), made.uSize) }.to_vec();
    // SAFETY: it is given back once, and nothing of it is used from here on.
    unsafe { DeltaFree(made.lpStart) };
    Ok(bytes)
}

/// The library that unpacks them is one of Windows'.
#[cfg(not(windows))]
fn apply(_: &[u8], _: &[u8]) -> Result<Vec<u8>, String> {
    Err("only Windows unpacks the files of its parts".to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn w_fr4_a_file_that_is_not_packed_is_taken_as_it_is() {
        let file = "\u{FEFF}<a/>".as_bytes().to_vec();
        assert_eq!(text(b"", file).as_deref(), Ok("<a/>"));
        assert!(text(b"", b"DCM\x01PA30 and no more".to_vec()).is_err());
        assert!(text(b"", vec![0xFF, 0xFE]).is_err());
    }
}
