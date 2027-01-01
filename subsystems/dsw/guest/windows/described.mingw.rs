//! What an app is called and how it looks in a list, out of its program's own file, as Windows' desktop has both.

use std::ptr::null_mut;

use dsx_base::png::{encode, Rgba};
use dsx_guest_windows::checked::{LARGEST_ICON, LONGEST_NAME};
use dsx_guest_windows::types::envelope::Body;
use dsx_guest_windows::types::AppDescribed;
use windows_sys::core::w;
use windows_sys::Win32::Graphics::Gdi::{
    DeleteObject, GetDC, GetDIBits, ReleaseDC, BITMAPINFO, BITMAPINFOHEADER, BI_RGB,
    DIB_RGB_COLORS, HBITMAP,
};
use windows_sys::Win32::Storage::FileSystem::{
    GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    DestroyIcon, GetIconInfo, PrivateExtractIconsW, HICON, ICONINFO,
};

/// How large the picture is, in points: enough for a taskbar at any scale.
const SIDE: i32 = 64;

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

/// The name that the file at `path` says of its program, in the first language that it has.
fn name(path: &str) -> Option<String> {
    let path = wide(path);
    // SAFETY: a path that ends with a zero, and as much room as the file asks for. What is found is inside of that.
    unsafe {
        let len = GetFileVersionInfoSizeW(path.as_ptr(), null_mut());
        if len == 0 {
            return None;
        }
        let mut all = vec![0u8; len as usize];
        if GetFileVersionInfoW(path.as_ptr(), 0, len, all.as_mut_ptr().cast()) == 0 {
            return None;
        }
        let find = |what: *const u16| {
            let (mut at, mut len) = (null_mut(), 0);
            let found = VerQueryValueW(all.as_ptr().cast(), what, &mut at, &mut len) != 0;
            (found && !at.is_null() && len != 0).then_some((at.cast::<u16>(), len as usize))
        };
        let (language, _) = find(w!(r"\VarFileInfo\Translation")).filter(|(_, len)| *len >= 4)?;
        let (language, letters) = (language.read_unaligned(), language.add(1).read_unaligned());
        let what = format!(r"\StringFileInfo\{language:04x}{letters:04x}\FileDescription");
        let (text, len) = find(wide(&what).as_ptr())?;
        let text = String::from_utf16_lossy(std::slice::from_raw_parts(text, len));
        let text = text.trim_end_matches('\0').trim();
        (!text.is_empty() && text.len() <= LONGEST_NAME).then(|| text.to_owned())
    }
}

/// The points of `bitmap`, line after line from the top: blue, green, red and how much each covers.
///
/// # Safety
///
/// It is a bitmap that is there.
unsafe fn points(bitmap: HBITMAP) -> Option<Vec<u8>> {
    let mut form = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: SIDE,
            biHeight: -SIDE,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut points = vec![0u8; (SIDE * SIDE * 4) as usize];
    // SAFETY: as the caller says, and there is room for all lines in the form that is said.
    let lines = unsafe {
        let screen = GetDC(null_mut());
        let into = points.as_mut_ptr().cast();
        let count = SIDE as u32;
        let lines = GetDIBits(screen, bitmap, 0, count, into, &mut form, DIB_RGB_COLORS);
        ReleaseDC(null_mut(), screen);
        lines
    };
    (lines == SIDE).then_some(points)
}

fn picture(icon: HICON) -> Option<Vec<u8>> {
    let mut about = ICONINFO::default();
    // SAFETY: an icon that is there, and a place for what it is made of, which is this one's to take away.
    let (color, mask) = unsafe {
        if GetIconInfo(icon, &mut about) == 0 {
            return None;
        }
        let of = |bitmap: HBITMAP| (!bitmap.is_null()).then(|| points(bitmap)).flatten();
        let both = (of(about.hbmColor), of(about.hbmMask));
        DeleteObject(about.hbmColor);
        DeleteObject(about.hbmMask);
        both
    };
    let mut pixels = color?;
    // One from before there were parts that cover says with its other bitmap where it is not.
    if pixels.chunks_exact(4).all(|one| one[3] == 0) {
        let mask = mask?;
        for (one, out) in pixels.chunks_exact_mut(4).zip(mask.chunks_exact(4)) {
            one[3] = if out[0] == 0 { 0xFF } else { 0 };
        }
    }
    pixels.chunks_exact_mut(4).for_each(|one| one.swap(0, 2));
    let image = Rgba {
        width: SIDE as u32,
        height: SIDE as u32,
        pixels,
    };
    Some(encode(&image, true)).filter(|png| png.len() <= LARGEST_ICON)
}

/// The app whose program is the file `app`. `None` for one that says nothing of itself.
pub fn described(app: &str) -> Option<Body> {
    let name = name(app);
    let mut icon: HICON = null_mut();
    let mut path = [0u16; 260];
    let text = wide(app);
    if text.len() <= path.len() {
        path[..text.len()].copy_from_slice(&text);
        // SAFETY: a path that ends with a zero, and a place for one icon.
        unsafe { PrivateExtractIconsW(path.as_ptr(), 0, SIDE, SIDE, &mut icon, null_mut(), 1, 0) };
    }
    let picture = (!icon.is_null()).then(|| picture(icon)).flatten();
    if !icon.is_null() {
        // SAFETY: it was made just now, and nobody else has it.
        unsafe { DestroyIcon(icon) };
    }
    if app.is_empty() || name.is_none() && picture.is_none() {
        return None;
    }
    Some(Body::AppDescribed(AppDescribed {
        app_id: app.to_owned(),
        name: name.unwrap_or_default(),
        icon_png: picture.unwrap_or_default(),
    }))
}
