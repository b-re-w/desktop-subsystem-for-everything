//! What the user's keyboard types on a Mac, for a guest that types with it itself: the layout of the
//! input source the user chose, or of the one an input method types over.

use std::ffi::c_void;

use super::seat_keys::{code_of_mac, combining_mark, is_typed, layout_key, SeatLayout};
use crate::objc::class;
use objc2::msg_send;

#[link(name = "Carbon", kind = "framework")]
extern "C" {
    static kTISPropertyUnicodeKeyLayoutData: *const c_void;
    fn TISCopyCurrentKeyboardLayoutInputSource() -> *const c_void;
    fn TISGetInputSourceProperty(source: *const c_void, key: *const c_void) -> *const c_void;
    fn LMGetKbdType() -> u8;
    fn UCKeyTranslate(
        layout: *const u8,
        code: u16,
        action: u16,
        modifiers: u32,
        keyboard: u32,
        options: u32,
        dead: *mut u32,
        most: usize,
        length: *mut usize,
        text: *mut u16,
    ) -> i32;
}

#[link(name = "CoreFoundation", kind = "framework")]
extern "C" {
    fn CFDataGetBytePtr(data: *const c_void) -> *const u8;
    fn CFRelease(object: *const c_void);
}

/// `shiftKey`, `alphaLock` and `optionKey` as [`UCKeyTranslate`] takes them.
const SHIFT: u32 = 0x02;
const CAPS_LOCK: u32 = 0x04;
const OPTION: u32 = 0x08;
/// The space key's virtual key code.
const SPACE: u16 = 0x31;

/// What the key `code` types with `modifiers`, and whether it is a dead key.
///
/// # Safety
///
/// `layout` is a layout's data (`kTISPropertyUnicodeKeyLayoutData`), whose source is held.
unsafe fn typed(layout: *const u8, code: u16, modifiers: u32) -> (u32, bool) {
    let mut dead = 0u32;
    let mut translate = |code: u16, modifiers: u32| {
        let (mut text, mut length) = ([0u16; 8], 0usize);
        // SAFETY: the layout is the caller's, and the rest are locals of the sizes given.
        let failed = unsafe {
            UCKeyTranslate(
                layout,
                code,
                0,
                modifiers,
                u32::from(LMGetKbdType()),
                0,
                &mut dead,
                text.len(),
                &mut length,
                text.as_mut_ptr(),
            )
        };
        let text = &text[..if failed == 0 { length.min(8) } else { 0 }];
        // One character alone: a guest's keyboard types no more with a key.
        let mut all = char::decode_utf16(text.iter().copied());
        let first = all.next().and_then(Result::ok);
        (first.filter(|_| all.next().is_none()), dead != 0)
    };
    match translate(code, modifiers) {
        (None, true) => {
            // The mark by itself is what the space key gives after it.
            let (mark, _) = translate(SPACE, 0);
            match mark.and_then(combining_mark) {
                Some(mark) => (u32::from(mark), true),
                None => (0, false),
            }
        }
        (Some(character), _) if !character.is_control() => (u32::from(character), false),
        _ => (0, false),
    }
}

/// How long until a held key repeats, in milliseconds, and how often it does in a second.
fn repeat() -> (u32, u32) {
    let Ok(events) = class(c"NSEvent") else {
        return (500, 30);
    };
    // SAFETY: two class methods that take nothing.
    let (delay, interval): (f64, f64) = unsafe {
        (
            msg_send![events, keyRepeatDelay],
            msg_send![events, keyRepeatInterval],
        )
    };
    // A user who turned the repeat off has an interval nobody waits for.
    let rate = if interval > 0.0 && interval < 10.0 {
        (1.0 / interval).round() as u32
    } else {
        0
    };
    ((delay.clamp(0.0, 60.0) * 1000.0).round() as u32, rate)
}

/// The user's layout now. `None` for an input source without one. On the main thread, as the input
/// sources are.
pub fn current() -> Option<SeatLayout> {
    // SAFETY: the source is held until its layout was read, which lies in it.
    let keys = unsafe {
        let source = TISCopyCurrentKeyboardLayoutInputSource();
        if source.is_null() {
            return None;
        }
        let data = TISGetInputSourceProperty(source, kTISPropertyUnicodeKeyLayoutData);
        let layout = if data.is_null() {
            std::ptr::null()
        } else {
            CFDataGetBytePtr(data)
        };
        let keys = (!layout.is_null()).then(|| {
            (0..0x7f)
                .filter_map(|mac| Some((mac, code_of_mac(mac).filter(|code| is_typed(*code))?)))
                .filter_map(|(mac, code)| {
                    layout_key(code, |shift, option, caps| {
                        let held = |on: bool, bit: u32| if on { bit } else { 0 };
                        let modifiers =
                            held(shift, SHIFT) | held(option, OPTION) | held(caps, CAPS_LOCK);
                        typed(layout, mac, modifiers)
                    })
                })
                .collect::<Vec<_>>()
        });
        CFRelease(source);
        keys?
    };
    let (repeat_delay_ms, repeat_rate) = repeat();
    Some(SeatLayout {
        keys,
        repeat_delay_ms,
        repeat_rate,
    })
}
