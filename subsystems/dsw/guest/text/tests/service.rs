//! The text service in a window of this test's own, without Windows being told of it: nothing of it stays on the computer. The
//! field is Windows' own for text with looks (RichEdit), which takes text as an app of today does. This test is the agent.
#![cfg(windows)]

use std::cell::RefCell;
use std::ffi::c_void;

use dswtext::service::service;
use dswtext::words::{self, Change, Editor, Kind};
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED,
};
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::System::LibraryLoader::LoadLibraryW;
use windows::Win32::UI::Input::KeyboardAndMouse::SetFocus;
use windows::Win32::UI::TextServices::{CLSID_TF_ThreadMgr, ITfThreadMgr};
use windows::Win32::UI::WindowsAndMessaging::*;

/// `EM_SETEDITSTYLE`, and the style by which the field takes text of text services.
const SET_STYLE: u32 = 0x0400 + 204;
const TAKES_TEXT: isize = 0x0001_0000;

#[derive(Default)]
struct Agent {
    waits: Vec<Change>,
    done: u32,
    editor: Editor,
}

thread_local! {
    static AGENT: RefCell<Agent> = RefCell::default();
}

unsafe extern "system" fn agent(window: HWND, what: u32, one: WPARAM, other: LPARAM) -> LRESULT {
    match what {
        words::ASKS => {
            let all = AGENT.with_borrow_mut(|agent| std::mem::take(&mut agent.waits));
            for change in all {
                let bytes = change.bytes();
                let data = COPYDATASTRUCT {
                    dwData: words::TEXT,
                    cbData: bytes.len() as u32,
                    lpData: bytes.as_ptr() as *mut c_void,
                };
                let (to, data) = (HWND(one.0 as *mut c_void), LPARAM(&raw const data as isize));
                let own = WPARAM(window.0 as usize);
                // SAFETY: the data is there until this comes back.
                let taken = unsafe { SendMessageW(to, WM_COPYDATA, Some(own), Some(data)) };
                assert_eq!(taken, LRESULT(1));
            }
            LRESULT(1)
        }
        WM_COPYDATA => {
            // SAFETY: with this message Windows gives such a structure, and the bytes that it says.
            let (kind, bytes) = unsafe {
                let data = &*(other.0 as *const COPYDATASTRUCT);
                let bytes = std::slice::from_raw_parts(data.lpData.cast(), data.cbData as usize);
                (data.dwData, bytes)
            };
            AGENT.with_borrow_mut(|agent| match kind {
                words::EDITOR => agent.editor = Editor::read(bytes).unwrap(),
                words::DONE => agent.done += u32::from_le_bytes(bytes.try_into().unwrap()),
                _ => panic!("the service says {kind:#x}"),
            });
            LRESULT(1)
        }
        // SAFETY: what Windows gave, handed on.
        _ => unsafe { DefWindowProcW(window, what, one, other) },
    }
}

/// Lets the windows of this thread do what they have to, until `is_so`.
fn until(what: &str, is_so: impl Fn(&Agent) -> bool) {
    for _ in 0..500 {
        let mut message = MSG::default();
        // SAFETY: a place for a message of this thread's windows.
        unsafe {
            while PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
                let _ = TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }
        if AGENT.with_borrow(&is_so) {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    let editor = AGENT.with_borrow(|agent| agent.editor.clone());
    panic!("{what} does not come: {editor:?}");
}

fn units(text: &str) -> Vec<u16> {
    text.encode_utf16().collect()
}

fn text_of(window: HWND) -> String {
    let mut text = [0; 256];
    // SAFETY: a window of this thread's, and as much room as said.
    let len = unsafe { GetWindowTextW(window, &mut text) };
    String::from_utf16_lossy(&text[..len as usize])
}

#[test]
#[ignore = "shows a window and takes the keyboard"]
fn w_fr6_what_the_host_composes_is_composed_in_the_field_and_the_field_is_told_of() {
    let class: Vec<u16> = words::AGENT.encode_utf16().chain([0]).collect();
    let service_class: Vec<u16> = words::SERVICE.encode_utf16().chain([0]).collect();
    // SAFETY: windows of this thread's, names that end with a zero, and Windows' own objects on their thread.
    let (top, field, manager) = unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).unwrap();
        RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(agent),
            lpszClassName: PCWSTR(class.as_ptr()),
            ..WNDCLASSW::default()
        });
        let window = |class, style, parent, size| {
            let (none, how) = (PCWSTR::null(), WINDOW_EX_STYLE::default());
            CreateWindowExW(
                how, class, none, style, 90, 90, size, size, parent, None, None, None,
            )
        };
        let hidden = Some(HWND_MESSAGE);
        window(PCWSTR(class.as_ptr()), WINDOW_STYLE(0), hidden, 0).unwrap();
        LoadLibraryW(w!("msftedit.dll")).unwrap();
        let top = window(w!("STATIC"), WS_POPUP | WS_VISIBLE, None, 300).unwrap();
        let field = window(w!("RICHEDIT50W"), WS_CHILD | WS_VISIBLE, Some(top), 200).unwrap();
        let style = Some(LPARAM(TAKES_TEXT));
        SendMessageW(field, SET_STYLE, Some(WPARAM(TAKES_TEXT as usize)), style);
        let manager: ITfThreadMgr =
            CoCreateInstance(&CLSID_TF_ThreadMgr, None, CLSCTX_INPROC_SERVER).unwrap();
        (top, field, manager)
    };
    // SAFETY: as above.
    let (service, own) = unsafe {
        let client = manager.Activate().unwrap();
        let _ = SetForegroundWindow(top);
        SetFocus(Some(field)).unwrap();
        let service = service();
        service.ActivateEx(&manager, client, 0).unwrap();
        let name = PCWSTR(service_class.as_ptr());
        let own = FindWindowExW(Some(HWND_MESSAGE), None, name, None).unwrap();
        (service, own)
    };
    until("the field", |agent| agent.editor.kind == Kind::Text);
    AGENT.with_borrow(|agent| assert_eq!(agent.editor.window, top.0 as usize as u32));
    let does = |changes: Vec<Change>| {
        let count = AGENT.with_borrow_mut(|agent| {
            agent.done = 0;
            agent.waits.extend(changes);
            agent.waits.len() as u32
        });
        // SAFETY: a message without anything to the service's window.
        unsafe { PostMessageW(Some(own), words::THERE_IS, WPARAM(0), LPARAM(0)).unwrap() };
        until("that it is done", |agent| agent.done == count);
    };
    let composes = |text: &str| Change::Composes {
        text: units(text),
        cursor: units(text).len() as u32,
    };
    let types = |text: &str| Change::Types { text: units(text) };
    does(vec![composes("ㅎ"), composes("하"), composes("한")]);
    assert_eq!(text_of(field), "한");
    until("what is composed", |agent| agent.editor.composed == (0, 1));
    AGENT.with_borrow(|agent| assert!(agent.editor.cursor.is_some()));
    does(vec![types("한"), composes("그")]);
    assert_eq!(text_of(field), "한그");
    until("the next one", |agent| agent.editor.composed == (1, 2));
    // Taken back letter by letter, until there is nothing of it.
    does(vec![composes("ㄱ"), composes("")]);
    assert_eq!(text_of(field), "한");
    does(vec![types("국어")]);
    assert_eq!(text_of(field), "한국어");
    // A word is made anew, as when it is turned into other letters.
    does(vec![
        Change::Deletes {
            before: 3,
            after: 0,
        },
        composes("韓國語"),
        types("韓國語"),
    ]);
    assert_eq!(text_of(field), "韓國語");
    until("the word", |agent| {
        agent.editor.text.starts_with(&units("韓國語"))
            && agent.editor.composed.0 == agent.editor.composed.1
    });
    AGENT.with_borrow(|agent| assert_eq!(agent.editor.selection, (3, 3)));
    // SAFETY: what was begun above.
    unsafe {
        service.Deactivate().unwrap();
        manager.Deactivate().unwrap();
        DestroyWindow(top).unwrap();
    }
}
