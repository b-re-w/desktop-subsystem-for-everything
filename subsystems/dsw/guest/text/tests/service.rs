//! The text service in a window of this test's own, without Windows being told of it: nothing of it stays on the computer. The
//! field is Windows' own for text with looks (RichEdit), which takes text as an app of today does. This test is the agent.
#![cfg(windows)]

use std::cell::RefCell;
use std::ffi::c_void;
use std::os::windows::process::CommandExt;

use dswtext::service::service;
use dswtext::words::{self, Change, Editor, Kind};
use windows::core::{w, BOOL, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED,
};
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::System::LibraryLoader::LoadLibraryW;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    SendInput, SetFocus, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYBD_EVENT_FLAGS,
    KEYEVENTF_KEYUP, VIRTUAL_KEY, VK_A,
};
use windows::Win32::UI::TextServices::{CLSID_TF_ThreadMgr, ITfTextInputProcessorEx, ITfThreadMgr};
use windows::Win32::UI::WindowsAndMessaging::*;

/// `EM_SETEDITSTYLE`, and the style by which the field takes text of text services.
const SET_STYLE: u32 = 0x0400 + 204;
const TAKES_TEXT: isize = 0x0001_0000;

#[derive(Default, Clone)]
struct Agent {
    waits: Vec<Change>,
    done: u32,
    editor: Editor,
    /// The service that told of it.
    service: HWND,
    /// The process whose text it is of, where others may tell of theirs as well.
    of: Option<u32>,
}

fn process(window: HWND) -> u32 {
    let mut process = 0;
    // SAFETY: a window that may be gone, and a place for the number.
    unsafe { GetWindowThreadProcessId(window, Some(&mut process)) };
    process
}

thread_local! {
    static AGENT: RefCell<Agent> = RefCell::default();
}

unsafe extern "system" fn agent(window: HWND, what: u32, one: WPARAM, other: LPARAM) -> LRESULT {
    // A test that failed has its windows until its thread is gone, and this not any more.
    if AGENT.try_with(|_| ()).is_err() {
        // SAFETY: what Windows gave, handed on.
        return unsafe { DefWindowProcW(window, what, one, other) };
    }
    match what {
        words::ASKS => {
            let all = AGENT.with_borrow_mut(|agent| std::mem::take(&mut agent.waits));
            println!("  it asks, and {} wait", all.len());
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
            let from = HWND(one.0 as *mut c_void);
            if AGENT.with_borrow(|agent| agent.of.is_some_and(|of| of != process(from))) {
                return LRESULT(1);
            }
            AGENT.with_borrow_mut(|agent| match kind {
                words::EDITOR => {
                    (agent.editor, agent.service) = (Editor::read(bytes).unwrap(), from);
                }
                words::WHY => println!("it says why: {}", String::from_utf8_lossy(bytes)),
                words::DONE => {
                    agent.done += {
                        println!("  it did {bytes:?}");
                        u32::from_le_bytes(bytes.try_into().unwrap())
                    }
                }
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
    if !comes(is_so) {
        let editor = AGENT.with_borrow(|agent| agent.editor.clone());
        panic!("{what} does not come: {editor:?}");
    }
}

/// Whether it is so within five seconds.
fn comes(is_so: impl Fn(&Agent) -> bool) -> bool {
    for _ in 0..500 {
        let mut message = MSG::default();
        // SAFETY: a place for a message of this thread's windows.
        unsafe {
            while PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
                let _ = TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }
        // A question of what another window has may bring news to this one.
        if is_so(&AGENT.with_borrow(Agent::clone)) {
            return true;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    false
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

/// A field of a window that is shown, with the service in its thread.
struct Scene {
    top: HWND,
    field: HWND,
    manager: ITfThreadMgr,
    service: ITfTextInputProcessorEx,
    own: HWND,
}

/// Begins one with a field of the class `kind`.
fn scene(kind: PCWSTR) -> Scene {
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
        let field = window(kind, WS_CHILD | WS_VISIBLE, Some(top), 200).unwrap();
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
    Scene {
        top,
        field,
        manager,
        service,
        own,
    }
}

impl Scene {
    /// Has the service do `changes`, and waits until it says that it did.
    fn does(&self, changes: Vec<Change>) {
        let count = self.has(changes);
        until("that it is done", |agent| agent.done == count);
    }

    /// Tells the service that there are `changes`. How many it is to say are done.
    fn has(&self, changes: Vec<Change>) -> u32 {
        let count = AGENT.with_borrow_mut(|agent| {
            agent.done = 0;
            agent.waits.extend(changes);
            agent.waits.len() as u32
        });
        // SAFETY: a message without anything to the service's window.
        unsafe { PostMessageW(Some(self.own), words::THERE_IS, WPARAM(0), LPARAM(0)).unwrap() };
        count
    }

    fn ends(self) {
        // SAFETY: what was begun above.
        unsafe {
            self.service.Deactivate().unwrap();
            self.manager.Deactivate().unwrap();
            DestroyWindow(self.top).unwrap();
        }
    }
}

fn composes(text: &str) -> Change {
    Change::Composes {
        text: units(text),
        cursor: units(text).len() as u32,
    }
}

fn types(text: &str) -> Change {
    Change::Types { text: units(text) }
}

#[test]
#[ignore = "shows a window and takes the keyboard"]
fn w_fr6_what_the_host_composes_is_composed_in_the_field_and_the_field_is_told_of() {
    let scene = scene(w!("RICHEDIT50W"));
    until("the field", |agent| agent.editor.kind == Kind::Text);
    AGENT.with_borrow(|agent| assert_eq!(agent.editor.window, scene.top.0 as usize as u32));
    scene.does(vec![composes("ㅎ"), composes("하"), composes("한")]);
    assert_eq!(text_of(scene.field), "한");
    until("what is composed", |agent| agent.editor.composed == (0, 1));
    AGENT.with_borrow(|agent| assert!(agent.editor.cursor.is_some()));
    scene.does(vec![types("한"), composes("그")]);
    assert_eq!(text_of(scene.field), "한그");
    until("the next one", |agent| agent.editor.composed == (1, 2));
    // Taken back letter by letter, until there is nothing of it.
    scene.does(vec![composes("ㄱ"), composes("")]);
    assert_eq!(text_of(scene.field), "한");
    scene.does(vec![types("국어")]);
    assert_eq!(text_of(scene.field), "한국어");
    // A word is made anew, as when it is turned into other letters.
    scene.does(vec![
        Change::Deletes {
            before: 3,
            after: 0,
        },
        composes("韓國語"),
        types("韓國語"),
    ]);
    assert_eq!(text_of(scene.field), "韓國語");
    until("the word", |agent| {
        agent.editor.text.starts_with(&units("韓國語"))
            && agent.editor.composed.0 == agent.editor.composed.1
    });
    AGENT.with_borrow(|agent| assert_eq!(agent.editor.selection, (3, 3)));
    scene.ends();
}

/// Presses `key` and lets go of it.
fn presses(key: VIRTUAL_KEY) {
    let does = |how| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: key,
                dwFlags: how,
                ..KEYBDINPUT::default()
            },
        },
    };
    let both = [does(KEYBD_EVENT_FLAGS(0)), does(KEYEVENTF_KEYUP)];
    // SAFETY: as many keys as said, of the size said.
    assert_eq!(unsafe { SendInput(&both, size_of::<INPUT>() as i32) }, 2);
}

/// The windows of the thread of `window` that are seen now, by their class.
fn seen(window: HWND) -> Vec<String> {
    unsafe extern "system" fn each(window: HWND, all: LPARAM) -> BOOL {
        let mut class = [0; 128];
        // SAFETY: the list of the caller, which waits, and as much room as said.
        unsafe {
            if IsWindowVisible(window).as_bool() {
                let len = GetClassNameW(window, &mut class) as usize;
                let all = &mut *(all.0 as *mut Vec<String>);
                all.push(String::from_utf16_lossy(&class[..len]));
            }
        }
        true.into()
    }
    let mut all: Vec<String> = Vec::new();
    // SAFETY: a window that may be gone, and the list is there until this comes back.
    let _ = unsafe {
        let thread = GetWindowThreadProcessId(window, None);
        EnumThreadWindows(thread, Some(each), LPARAM(&raw mut all as isize))
    };
    all
}

/// What the field `field` of another program has.
fn text_there(field: HWND) -> String {
    let mut text = [0u16; 256];
    let (size, into) = (WPARAM(text.len()), LPARAM(text.as_mut_ptr() as isize));
    // SAFETY: Windows itself brings this message's text from one process to another.
    let len = unsafe { SendMessageW(field, WM_GETTEXT, Some(size), Some(into)) };
    String::from_utf16_lossy(&text[..len.0 as usize])
}

/// The window of Windows' own editor that the process `of` has, and its field.
fn editor_of(of: u32) -> Option<(HWND, HWND)> {
    let mut top = None;
    // SAFETY: questions about windows that may be gone.
    unsafe {
        while let Ok(next) = FindWindowExW(None, top, w!("Notepad"), None) {
            if process(next) == of {
                let field = FindWindowExW(Some(next), None, w!("Edit"), None).ok()?;
                return Some((next, field));
            }
            top = Some(next);
        }
    }
    None
}

/// Windows is told of the service and has every app use it, as in a guest, and its own editor is opened, which knows input
/// methods only by the older way (IMM32). That stays, so it is only for a computer that is thrown away behind it, and the
/// one who starts it says so.
#[test]
#[ignore = "changes the input method of this computer"]
fn w_fr6_windows_own_editor_is_given_what_is_composed() {
    if std::env::var_os("DSW_TEST_MAY_CHANGE_THE_INPUT").is_none() {
        println!("left out: DSW_TEST_MAY_CHANGE_THE_INPUT is not set");
        return;
    }
    let runs = |program: &str, all: &[&str]| {
        let done = std::process::Command::new(program).args(all).output();
        assert!(done.unwrap().status.success(), "{program} {all:?}");
    };
    let own = std::env::current_exe().unwrap();
    let mut all = own.ancestors().map(|folder| folder.join("dswtext.dll"));
    let library = all.find(|file| file.is_file());
    let library = library.expect("the library is not built");
    let id = format!("{{{:?}}}", dswtext::register::SERVICE);
    let key = format!(r"HKLM\SOFTWARE\Classes\CLSID\{id}\InprocServer32");
    let library = library.to_string_lossy();
    runs("reg", &["add", &key, "/ve", "/d", &library, "/f"]);
    let model = ["add", &key, "/v", "ThreadingModel", "/d", "Apartment", "/f"];
    runs("reg", &model);
    dswtext::register::add(&[0x0409]).unwrap();
    let (uses, steps) = dswtext::register::use_it(&[0x0409]);
    println!("used: {uses}, {steps:#?}");
    let class: Vec<u16> = words::AGENT.encode_utf16().chain([0]).collect();
    // SAFETY: a window of this thread's that nobody sees, and a name that ends with a zero.
    unsafe {
        RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(agent),
            lpszClassName: PCWSTR(class.as_ptr()),
            ..WNDCLASSW::default()
        });
        let (name, none) = (PCWSTR(class.as_ptr()), PCWSTR::null());
        let (how, style, hidden) = (WINDOW_EX_STYLE(0), WINDOW_STYLE(0), Some(HWND_MESSAGE));
        CreateWindowExW(how, name, none, style, 0, 0, 0, 0, hidden, None, None, None).unwrap();
    }
    let mut all_well = true;
    let ways = [
        "",
        "nothing",
        "focus",
        "context",
        "open",
        "older open",
        "associate",
        "layout",
        "place",
        "reach",
    ];
    for (which, way) in ways.into_iter().enumerate() {
        let which = which + 1;
        println!("=== editor {which}: {way}");
        let mut editor = std::process::Command::new("notepad.exe")
            .env("DSW_TEST_WAY", way)
            .spawn()
            .unwrap();
        let of = editor.id();
        AGENT.set(Agent {
            of: Some(of),
            ..Agent::default()
        });
        assert!(
            comes(|_| editor_of(of).is_some()),
            "the editor shows no field"
        );
        let (top, field) = editor_of(of).unwrap();
        // SAFETY: a window that may be gone.
        let is_front = unsafe { SetForegroundWindow(top) };
        // As the agent does it, which looks after the first app that the user is in.
        let has_come = which != 1 && way != "reach";
        let mut times = 0;
        let is_told = loop {
            if !has_come {
                times += 1;
                dswtext::register::reach(top.0 as usize, &[0x0409]);
            }
            let is_told = comes(|agent| agent.editor.kind == Kind::Text);
            if is_told || times == 2 || has_come {
                break is_told;
            }
        };
        println!("asked {times} times");
        println!("in front: {is_front:?}, told: {is_told}");
        all_well &= is_told;
        // SAFETY: a question.
        unsafe { println!("the front is the editor: {}", GetForegroundWindow() == top) };
        let mut number = 0;
        let mut does = |change: Change| {
            let what = format!("{change:?}");
            let service = AGENT.with_borrow_mut(|agent| {
                (agent.done, agent.waits) = (0, vec![change]);
                agent.service
            });
            let there_is = words::THERE_IS;
            // SAFETY: a message without anything to a window that may be gone.
            let _ = unsafe { PostMessageW(Some(service), there_is, WPARAM(0), LPARAM(0)) };
            let is_done = comes(|agent| agent.done == 1);
            // What the app does of it may wait for an answer of this thread.
            let since = std::time::Instant::now();
            while since.elapsed().as_millis() < 200 {
                comes(|_| true);
            }
            let (text, seen) = (text_there(field), seen(field));
            println!("{what}: done {is_done}, the text is {text:?}, seen {seen:?}");
            if let Some(folder) = std::env::var_os("DSW_TEST_PICTURES") {
                number += 1;
                let file = std::path::Path::new(&folder).join(format!("{which}-{number}.png"));
                let does = format!(
                    "Add-Type -A System.Windows.Forms,System.Drawing; \
                     $b = New-Object Drawing.Bitmap 1024, 768; \
                     [Drawing.Graphics]::FromImage($b).CopyFromScreen(0, 0, 0, 0, $b.Size); \
                     $b.Save('{}')",
                    file.display()
                );
                let mut shows = std::process::Command::new("powershell");
                let mut shows = shows
                    .args(["-NoProfile", "-WindowStyle", "Hidden", "-Command", &does])
                    .creation_flags(0x0800_0000)
                    .spawn()
                    .unwrap();
                while shows.try_wait().unwrap().is_none() {
                    comes(|_| true);
                }
            }
            all_well &= is_done;
        };
        if is_told {
            for text in ["ㅎ", "하", "한"] {
                does(composes(text));
            }
            does(types("한"));
            presses(VK_A);
            does(types("글"));
            all_well &= text_there(field) == "한a글";
        }
        editor.kill().unwrap();
        editor.wait().unwrap();
    }
    assert!(all_well, "what came is said above");
}
