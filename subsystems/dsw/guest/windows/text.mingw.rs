//! The agent's window by which the services in the apps reach it ([`dswtext`]), and the way to them.

use std::cell::RefCell;
use std::collections::HashMap;
use std::ptr::null_mut;

use dsw_guest_windows::seen::Handle;
use dsw_guest_windows::typed::{Service, Typed};
use dswtext::words::{self, Change, Editor};
use dsx_guest_windows::types::envelope::Body;
use dsx_guest_windows::types::GuestSays;
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::System::DataExchange::COPYDATASTRUCT;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP, KEYEVENTF_UNICODE,
};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use crate::started;

/// How long an app has for what it comes for itself.
const APP_TAKES: u32 = 1000;
/// How much an agent says of text that could not be put into an app, and how long each of it may be.
const MOST_SAID: usize = 32;
const LONGEST_SAID: usize = 160;

thread_local! {
    static TYPED: RefCell<Typed> = RefCell::default();
    /// What the host's log is to have of it, and how much there was.
    static SAID: RefCell<(Vec<String>, usize)> = const { RefCell::new((Vec::new(), 0)) };
}

/// Notes `what` for the host's log. An app is not believed to say little.
fn note(what: String) {
    SAID.with_borrow_mut(|(all, count)| {
        if *count < MOST_SAID {
            *count += 1;
            all.push(what);
        }
    });
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

fn process(window: HWND) -> u32 {
    let mut process = 0;
    // SAFETY: a window that may be gone, and a place for the number.
    unsafe { GetWindowThreadProcessId(window, &mut process) };
    process
}

/// The class of `window`, which says what kind of app it is and nothing of what is in it.
fn called(window: HWND) -> String {
    let mut class = [0; 64];
    // SAFETY: a window that may be gone, and as much room as said.
    let len = unsafe { GetClassNameW(window, class.as_mut_ptr(), class.len() as i32) };
    let class = String::from_utf16_lossy(&class[..len.max(0) as usize]);
    class.replace(char::is_control, " ")
}

pub struct Text {
    window: HWND,
    /// Has this thread look for news.
    heard: fn(),
    /// How often each thread was asked to use the service, with the window of it that the user was in first.
    asked: RefCell<HashMap<u32, (Handle, u32)>>,
}

thread_local! {
    static HEARD: std::cell::Cell<Option<fn()>> = const { std::cell::Cell::new(None) };
}

impl Text {
    /// `heard` is called whenever there may be news.
    pub fn new(heard: fn()) -> Text {
        HEARD.set(Some(heard));
        let class = wide(words::AGENT);
        // SAFETY: a class with a function of this program's, and a window of it that nobody sees.
        let window = unsafe {
            RegisterClassW(&WNDCLASSW {
                lpfnWndProc: Some(says),
                lpszClassName: class.as_ptr(),
                ..Default::default()
            });
            CreateWindowExW(
                0,
                class.as_ptr(),
                null_mut(),
                0,
                0,
                0,
                0,
                0,
                HWND_MESSAGE,
                null_mut(),
                null_mut(),
                std::ptr::null(),
            )
        };
        // An app with fewer rights than this one, as one of the store, tells of its text too.
        for what in [WM_COPYDATA, words::ASKS] {
            // SAFETY: this one's own window.
            unsafe { ChangeWindowMessageFilterEx(window, what, MSGFLT_ALLOW, null_mut()) };
        }
        Text {
            window,
            heard,
            asked: RefCell::default(),
        }
    }

    /// Brings the service to the app of `window`, which the user is in now. Each is asked once as it comes, and once more
    /// when there is text for it and it has no place for that: the first of a session may have been asked too early.
    pub fn is_in(&self, window: Handle) {
        self.reach(window, 1);
    }

    fn reach(&self, window: Handle, most: u32) {
        // SAFETY: a question about a window that may be gone.
        let thread = unsafe { GetWindowThreadProcessId(window as HWND, null_mut()) };
        let mut asked = self.asked.borrow_mut();
        // The number of a thread that is gone may be another one's.
        // SAFETY: only a question.
        asked.retain(|_, (window, _)| unsafe { IsWindow(*window as HWND) } != 0);
        let (_, times) = asked.entry(thread).or_insert((window, 0));
        if *times < most {
            *times += 1;
            dswtext::register::reach(window as usize, &started::languages());
        }
    }

    /// Does `change` in the app's window `window`.
    pub fn put(&self, window: Handle, change: Change) {
        self.look_after();
        let service = TYPED.with_borrow_mut(|typed| typed.put(window, change.clone()));
        match service {
            Some(service) => {
                // SAFETY: a message without anything to a window that may be gone.
                let is_sent = unsafe { PostMessageW(service as HWND, words::THERE_IS, 0, 0) };
                if is_sent == 0 {
                    TYPED.with_borrow_mut(|typed| typed.is_gone(service));
                }
            }
            None => {
                self.reach(window, 2);
                // An app without a place for text of an input method reads keys. What is typed comes to it as these, and
                // what is only composed is nothing for it.
                match change {
                    Change::Types { text } => types(&text),
                    _ => note(format!(
                        "what is composed is lost: {} did not say where it types",
                        called(window as HWND)
                    )),
                }
                TYPED.with_borrow_mut(|typed| typed.is_settled(window));
            }
        }
        (self.heard)();
    }

    /// Lets go of services whose app or thread ended.
    fn look_after(&self) {
        let all = TYPED.with_borrow(Typed::services);
        for service in all {
            // SAFETY: only a question.
            if unsafe { IsWindow(service as HWND) } == 0 {
                TYPED.with_borrow_mut(|typed| typed.is_gone(service));
            }
        }
    }

    /// What the host is to hear. `of` is as for [`Typed::news`], and only the windows that `has` are told of.
    pub fn news(
        &self,
        has: impl Fn(Handle) -> bool,
        of: impl Fn(Handle) -> Option<(i32, (i32, i32))>,
    ) -> Vec<Body> {
        self.look_after();
        TYPED.with_borrow_mut(|typed| {
            // SAFETY: only a question.
            typed.keep(has, |window| unsafe { IsWindow(window as HWND) } != 0);
            let mut news = typed.news(of);
            let said = SAID.with_borrow_mut(|(all, _)| std::mem::take(all));
            let said = said.into_iter().map(|what| GuestSays { what });
            news.extend(said.map(Body::GuestSays));
            news
        })
    }
}

impl Drop for Text {
    fn drop(&mut self) {
        // SAFETY: this one's own window.
        unsafe { DestroyWindow(self.window) };
    }
}

/// Types `text` by keys that stand for letters.
fn types(text: &[u16]) {
    let key = |unit: u16, up: u32| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: 0,
                wScan: unit,
                dwFlags: KEYEVENTF_UNICODE | up,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    };
    let all: Vec<INPUT> = text
        .iter()
        .flat_map(|unit| [key(*unit, 0), key(*unit, KEYEVENTF_KEYUP)])
        .collect();
    let size = size_of::<INPUT>() as i32;
    // SAFETY: as many keys as said, of the size said.
    unsafe { SendInput(all.len() as u32, all.as_ptr(), size) };
}

/// Gives the service what there is for it. It waits for that, so it takes it at once.
fn give(own: HWND, service: Service) {
    let all = TYPED.with_borrow_mut(|typed| typed.come(service));
    let count = all.len() as u32;
    let mut lost = 0;
    for change in all {
        let bytes = change.bytes();
        let data = COPYDATASTRUCT {
            dwData: words::TEXT,
            cbData: bytes.len() as u32,
            lpData: bytes.as_ptr() as *mut _,
        };
        let mut taken = 0;
        // SAFETY: what is given is there until the service has answered, or never will.
        unsafe {
            SendMessageTimeoutW(
                service as HWND,
                WM_COPYDATA,
                own as WPARAM,
                &raw const data as LPARAM,
                SMTO_ABORTIFHUNG,
                APP_TAKES,
                &mut taken,
            )
        };
        lost += u32::from(taken == 0);
    }
    if lost != 0 && count != 0 {
        // It says nothing of these.
        TYPED.with_borrow_mut(|typed| typed.is_done(service, lost));
        say_heard();
    }
}

fn say_heard() {
    if let Some(heard) = HEARD.get() {
        heard();
    }
}

unsafe extern "system" fn says(window: HWND, what: u32, one: WPARAM, other: LPARAM) -> LRESULT {
    match what {
        words::ASKS => {
            give(window, one);
            1
        }
        WM_COPYDATA => {
            // SAFETY: with this message Windows gives such a structure, and the bytes that it says.
            let (kind, bytes) = unsafe {
                let data = &*(other as *const COPYDATASTRUCT);
                let bytes = match data.lpData.is_null() {
                    true => &[][..],
                    false => {
                        std::slice::from_raw_parts(data.lpData.cast::<u8>(), data.cbData as usize)
                    }
                };
                (data.dwData, bytes)
            };
            match kind {
                words::EDITOR => {
                    // An app tells of its own windows alone.
                    let editor = Editor::read(bytes);
                    let editor = editor.filter(|editor| {
                        let own = process(one as HWND);
                        own != 0 && process(editor.window as usize as HWND) == own
                    });
                    let Some(editor) = editor else { return 0 };
                    TYPED.with_borrow_mut(|typed| typed.is_at(one, editor));
                }
                words::DONE => {
                    let Ok(count) = bytes.try_into() else {
                        return 0;
                    };
                    let count = u32::from_le_bytes(count);
                    TYPED.with_borrow_mut(|typed| typed.is_done(one, count));
                }
                words::WHY => {
                    let why = String::from_utf8_lossy(&bytes[..bytes.len().min(LONGEST_SAID)]);
                    let why = why.replace(char::is_control, " ");
                    note(format!(
                        "text is lost in the process {}: {why}",
                        process(one as HWND)
                    ));
                }
                _ => return 0,
            }
            say_heard();
            1
        }
        // SAFETY: what Windows gave, handed on.
        _ => unsafe { DefWindowProcW(window, what, one, other) },
    }
}
