//! The text service in a window of this test's own, without Windows being told of it: nothing of it stays on the computer. The
//! field is Windows' own for text with looks (RichEdit), which takes text as an app of today does. This test is the agent.
#![cfg(windows)]

use std::cell::RefCell;
use std::ffi::c_void;

use dswtext::service::service;
use dswtext::words::{self, Change, Editor, Kind};
use windows::core::{implement, w, Interface, Result, BOOL, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED,
};
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::System::LibraryLoader::LoadLibraryW;
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Input::Ime::{
    ImmGetContext, ImmGetConversionStatus, ImmGetDefaultIMEWnd, ImmGetOpenStatus, ImmIsIME,
    ImmReleaseContext, ImmSetConversionStatus, IME_CMODE_NATIVE, IME_CONVERSION_MODE,
    IME_SENTENCE_MODE, IME_SMODE_NONE,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyboardLayout, LoadKeyboardLayoutW, SendInput, SetFocus, INPUT, INPUT_0, INPUT_KEYBOARD,
    KEYBDINPUT, KEYBD_EVENT_FLAGS, KEYEVENTF_KEYUP, KLF_ACTIVATE, VK_A, VK_HANGUL, VK_LEFT,
    VK_SHIFT,
};
use windows::Win32::UI::Shell::{DefSubclassProc, SetWindowSubclass};
use windows::Win32::UI::TextServices::{
    CLSID_TF_ThreadMgr, ITfCompositionSink, ITfContext, ITfContextComposition, ITfEditSession,
    ITfEditSession_Impl, ITfInsertAtSelection, ITfTextInputProcessorEx, ITfThreadMgr,
    INSERT_TEXT_AT_SELECTION_FLAGS, TF_DEFAULT_SELECTION, TF_ES_ASYNCDONTCARE, TF_ES_READ,
    TF_ES_READWRITE, TF_IAS_QUERYONLY, TF_SELECTION,
};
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
    client: u32,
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
    let (client, service, own) = unsafe {
        let client = manager.Activate().unwrap();
        let _ = SetForegroundWindow(top);
        SetFocus(Some(field)).unwrap();
        let service = service();
        service.ActivateEx(&manager, client, 0).unwrap();
        let name = PCWSTR(service_class.as_ptr());
        let own = FindWindowExW(Some(HWND_MESSAGE), None, name, None).unwrap();
        (client, service, own)
    };
    Scene {
        top,
        field,
        manager,
        client,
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

thread_local! {
    /// What the field was told of input methods: the message, and its flags.
    static TOLD: RefCell<Vec<(u32, usize, isize)>> = const { RefCell::new(Vec::new()) };
}

unsafe extern "system" fn hears(
    window: HWND,
    what: u32,
    one: WPARAM,
    other: LPARAM,
    _: usize,
    _: usize,
) -> LRESULT {
    let is_of_it = matches!(what, 0x010d..=0x010f | 0x0281..=0x0291 | WM_CHAR | WM_INPUTLANGCHANGE);
    if is_of_it {
        TOLD.with_borrow_mut(|told| told.push((what, one.0, other.0)));
    }
    // SAFETY: what Windows gave, handed on.
    unsafe { DefSubclassProc(window, what, one, other) }
}

/// The windows of this thread that are seen now, by their class.
fn seen() -> Vec<String> {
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
    // SAFETY: the list is there until this comes back.
    let _ = unsafe {
        EnumThreadWindows(
            GetCurrentThreadId(),
            Some(each),
            LPARAM(&raw mut all as isize),
        )
    };
    all
}

/// What the field lets a text service know of it.
#[implement(ITfEditSession)]
struct Asks(ITfContext);

impl ITfEditSession_Impl for Asks_Impl {
    fn DoEditSession(&self, ec: u32) -> Result<()> {
        let mut all = [TF_SELECTION::default()];
        let mut count = 0;
        // SAFETY: Windows' own objects in a session, and room for one selection.
        unsafe {
            let asked = self
                .0
                .GetSelection(ec, TF_DEFAULT_SELECTION, &mut all, &mut count);
            println!("its selection: {asked:?}, {count} of them");
            std::mem::ManuallyDrop::drop(&mut all[0].range);
            println!(
                "its flags: {:?}",
                self.0.GetStatus().map(|it| it.dwStaticFlags)
            );
            let window = self.0.GetActiveView().and_then(|view| view.GetWnd());
            println!("the window of its view: {window:?}");
        }
        Ok(())
    }
}

/// Puts a letter into the field in one of three ways.
#[implement(ITfEditSession)]
struct Puts(ITfContext, u32);

impl ITfEditSession_Impl for Puts_Impl {
    fn DoEditSession(&self, ec: u32) -> Result<()> {
        let letter = ['가' as u16];
        // SAFETY: Windows' own objects in a session for writing.
        let done = unsafe {
            (|| {
                let at: ITfInsertAtSelection = self.0.cast()?;
                if self.1 == 0 {
                    at.InsertTextAtSelection(ec, INSERT_TEXT_AT_SELECTION_FLAGS(0), &letter)?;
                    return Ok(());
                }
                let range = at.InsertTextAtSelection(ec, TF_IAS_QUERYONLY, &[])?;
                let makes: ITfContextComposition = self.0.cast()?;
                let composition =
                    makes.StartComposition(ec, &range, None::<&ITfCompositionSink>)?;
                let range = composition.GetRange()?;
                range.SetText(ec, 0, &letter)?;
                let all = self.0.GetEnd(ec)?;
                let mut moved = 0;
                all.ShiftStart(ec, -50, &mut moved, std::ptr::null())?;
                let (mut text, mut len) = ([0; 50], 0);
                all.GetText(ec, 0, &mut text, &mut len)?;
                println!(
                    "  there is {:?}",
                    String::from_utf16_lossy(&text[..len as usize])
                );
                if self.1 == 1 {
                    composition.EndComposition(ec)?;
                }
                Result::Ok(())
            })()
        };
        println!("  the way {}: {done:?}", self.1);
        Ok(())
    }
}

/// The field of Notepad and of most older apps, which knows input methods only by the older way (IMM32).
#[test]
#[ignore = "shows a window and takes the keyboard"]
fn w_fr6_a_field_of_the_older_way_is_given_what_is_composed_and_what_is_typed() {
    let scene = scene(w!("EDIT"));
    // SAFETY: a window of this thread's, and a function that is there as long as it.
    unsafe { SetWindowSubclass(scene.field, Some(hears), 1, 0).unwrap() };
    // SAFETY: Windows' own objects, on their thread.
    unsafe {
        let context = scene.manager.GetFocus().and_then(|it| it.GetTop());
        println!("the field's text for text services: {context:?}");
        if let Ok(context) = context {
            let asks: ITfEditSession = Asks(context.clone()).into();
            let how = TF_ES_READ | TF_ES_ASYNCDONTCARE;
            let asked = context.RequestEditSession(scene.client, &asks, how);
            println!("a session of it: {asked:?}");
        }
    }
    until("the field", |agent| agent.editor.kind == Kind::Text);
    let now = |what: &str| {
        let told = TOLD.with_borrow_mut(std::mem::take);
        let editor = AGENT.with_borrow(|agent| agent.editor.clone());
        let text = text_of(scene.field);
        println!(
            "{what}: {text:?}, told {told:x?}, seen {:?}, {editor:?}",
            seen()
        );
        told
    };
    now("the field");
    for way in [
        "as it is",
        "of its own language",
        "Korean",
        "as letters of a language",
    ] {
        println!("=== in the field: {way}");
        // SAFETY: Windows' own objects and a field, on their thread.
        unsafe {
            match way {
                "Korean" => println!(
                    "it types with {:?}",
                    LoadKeyboardLayoutW(w!("00000412"), KLF_ACTIVATE)
                ),
                "as letters of a language" => {
                    let of = ImmGetContext(scene.field);
                    println!(
                        "{:?}",
                        ImmSetConversionStatus(of, IME_CMODE_NATIVE, IME_SMODE_NONE)
                    );
                    let _ = ImmReleaseContext(scene.field, of);
                }
                _ => {}
            }
            let of = ImmGetContext(scene.field);
            let (mut one, mut two) = (IME_CONVERSION_MODE(0), IME_SENTENCE_MODE(0));
            let _ = ImmGetConversionStatus(of, Some(&mut one), Some(&mut two));
            println!(
                "its older way is {of:?}, open {:?}, {one:?}, {two:?}, its window {:?}, the layout {:?} is one of an input method: {:?}",
                ImmGetOpenStatus(of),
                ImmGetDefaultIMEWnd(scene.field),
                GetKeyboardLayout(0),
                ImmIsIME(GetKeyboardLayout(0)),
            );
            let _ = ImmReleaseContext(scene.field, of);
            let context = scene.manager.GetFocus().and_then(|it| it.GetTop()).unwrap();
            for how in 0..3 {
                let puts: ITfEditSession = Puts(context.clone(), how).into();
                let flags = TF_ES_READWRITE | TF_ES_ASYNCDONTCARE;
                let asked = context.RequestEditSession(scene.client, &puts, flags);
                let _ = comes(|_| false);
                now(&format!("put in the way {how}: {asked:?}"));
            }
        }
        scene.does(vec![composes("ㅎ")]);
        now("ㅎ of the service");
        scene.does(vec![types("하")]);
        now("하 of the service");
    }
    // One by one, as the host gives them.
    let mut is_told = true;
    for text in ["ㅎ", "하", "한"] {
        scene.does(vec![composes(text)]);
        let told = now(text);
        is_told &= told.iter().any(|(what, _, _)| *what == WM_IME_COMPOSITION);
    }
    scene.does(vec![types("한"), composes("그")]);
    now("한, and 그 behind it");
    scene.does(vec![types("글")]);
    let has_come = comes(|_| text_of(scene.field) == "한글");
    now("한글");
    assert!(has_come, "the text does not come");
    assert!(is_told, "the field does not hear of all that is composed");
    scene.ends();
}

/// A key that the app did not take yet goes before the text, and the text comes behind it with no other key.
#[test]
#[ignore = "shows a window and takes the keyboard"]
fn w_fr6_text_behind_a_key_waits_for_that_key_alone() {
    for kind in [w!("RICHEDIT50W"), w!("EDIT")] {
        let scene = scene(kind);
        until("the field", |agent| agent.editor.kind == Kind::Text);
        let mut before = String::new();
        for (key, letter) in [(VK_A, "a"), (VK_SHIFT, ""), (VK_HANGUL, ""), (VK_LEFT, "")] {
            let press = |up| INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 {
                    ki: KEYBDINPUT {
                        wVk: key,
                        dwFlags: up,
                        ..KEYBDINPUT::default()
                    },
                },
            };
            let both = [press(KEYBD_EVENT_FLAGS(0)), press(KEYEVENTF_KEYUP)];
            // SAFETY: as many keys as said, of the size said.
            let sent = unsafe { SendInput(&both, size_of::<INPUT>() as i32) };
            assert_eq!(sent, 2);
            let count = scene.has(vec![types("한")]);
            until(&format!("the text behind {key:?}"), |agent| {
                agent.done == count
            });
            before = format!("{before}{letter}한");
            until(&before, |_| text_of(scene.field) == before);
        }
        scene.ends();
    }
}

/// Windows is told of the service and has every app use it, as in a guest, and its own editor is opened. That stays, so it
/// is only for a computer that is thrown away behind it, and the one who starts it says so.
#[test]
#[ignore = "changes the input method of this computer"]
fn w_fr6_windows_own_editor_is_given_what_is_composed() {
    if std::env::var_os("DSW_TEST_MAY_CHANGE_THE_INPUT").is_none() {
        println!("left out: DSW_TEST_MAY_CHANGE_THE_INPUT is not set");
        return;
    }
    let runs = |program: &str, all: &[&str]| {
        let done = std::process::Command::new(program).args(all).output();
        let done = done.unwrap();
        println!(
            "{program} {all:?}: {}",
            String::from_utf8_lossy(&done.stdout)
        );
        done.status.success()
    };
    let own = std::env::current_exe().unwrap();
    let mut all = own.ancestors().map(|folder| folder.join("dswtext.dll"));
    let library = all
        .find(|file| file.is_file())
        .expect("the library is not built");
    let id = format!("{{{:?}}}", dswtext::register::SERVICE);
    let key = format!(r"HKLM\SOFTWARE\Classes\CLSID\{id}\InprocServer32");
    let library = library.to_string_lossy();
    assert!(runs("reg", &["add", &key, "/ve", "/d", &library, "/f"]));
    let model = ["add", &key, "/v", "ThreadingModel", "/d", "Apartment", "/f"];
    assert!(runs("reg", &model));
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
    let ctf = r"HKLM\SOFTWARE\Microsoft\CTF";
    let imm = r"HKLM\SOFTWARE\Microsoft\Windows NT\CurrentVersion\IMM";
    // SAFETY: only a question.
    println!("SM_IMMENABLED: {}", unsafe {
        GetSystemMetrics(SM_IMMENABLED)
    });
    runs("reg", &["query", &format!(r"{ctf}\TIP\{id}"), "/s"]);
    runs("reg", &["query", &format!(r"{ctf}\SystemShared")]);
    runs("reg", &["query", imm]);
    runs("reg", &["query", r"HKCU\Software\Microsoft\CTF", "/s"]);
    runs("reg", &["query", r"HKCU\Keyboard Layout", "/s"]);
    for way in ["the language asked for", "Korean asked for"] {
        println!("=== {way}");
        match way {
            "ctfmon anew" => {
                runs("taskkill", &["/f", "/im", "ctfmon.exe"]);
            }
            "LoadIMM" => {
                let shared = format!(r"{ctf}\SystemShared");
                runs(
                    "reg",
                    &[
                        "add",
                        imm,
                        "/v",
                        "LoadIMM",
                        "/t",
                        "REG_DWORD",
                        "/d",
                        "1",
                        "/f",
                    ],
                );
                runs(
                    "reg",
                    &[
                        "add",
                        &shared,
                        "/v",
                        "CUAS",
                        "/t",
                        "REG_DWORD",
                        "/d",
                        "1",
                        "/f",
                    ],
                );
            }
            "a language of Korean" => {
                println!("{:?}", dswtext::register::add(&[0x0412]));
                println!("{:#?}", dswtext::register::use_it(&[0x0412]));
            }
            _ => {}
        }
        let mut editor = std::process::Command::new("notepad.exe").spawn().unwrap();
        let of = Some(editor.id());
        AGENT.set(Agent {
            of,
            ..Agent::default()
        });
        let find = || {
            let (mut top, mut field) = (None, None);
            // SAFETY: questions about windows that may be gone.
            unsafe {
                while let Ok(next) = FindWindowExW(None, top, w!("Notepad"), None) {
                    top = Some(next);
                    if Some(process(next)) == of {
                        field = FindWindowExW(top, None, w!("Edit"), None).ok();
                        break;
                    }
                }
            }
            top.zip(field)
        };
        assert!(comes(|_| find().is_some()), "the editor shows no field");
        let (top, field) = find().unwrap();
        // SAFETY: a window that may be gone.
        let is_front = unsafe { SetForegroundWindow(top) };
        // SAFETY: questions about a window that may be gone, and a message to it.
        unsafe {
            let thread = GetWindowThreadProcessId(field, None);
            println!("it types with {:?}", GetKeyboardLayout(thread));
            if way != "as it is" {
                let is_korean = way == "Korean asked for";
                if is_korean {
                    println!("{:?}", dswtext::register::add(&[0x0412]));
                    println!("{:#?}", dswtext::register::use_it(&[0x0412]));
                    println!("{:?}", LoadKeyboardLayoutW(w!("00000412"), KLF_ACTIVATE));
                }
                let layout = LPARAM(if is_korean { 0x0412_0412 } else { 0x0409_0409 });
                println!(
                    "asked: {:?}",
                    PostMessageW(Some(field), WM_INPUTLANGCHANGEREQUEST, WPARAM(0), layout)
                );
            }
        }
        let is_told = comes(|agent| agent.editor.kind == Kind::Text);
        let now = AGENT.with_borrow(|agent| agent.editor.clone());
        println!("in front: {is_front:?}, told: {is_told}, {now:?}");
        runs("tasklist", &["/m", "dswtext.dll"]);
        runs(
            "tasklist",
            &["/m", "/fi", &format!("pid eq {}", editor.id())],
        );
        let begun = std::time::Instant::now();
        let text = || {
            let mut text = [0u16; 256];
            let (size, into) = (WPARAM(text.len()), LPARAM(text.as_mut_ptr() as isize));
            // SAFETY: Windows itself brings this message's text from one process to another.
            let len = unsafe { SendMessageW(field, WM_GETTEXT, Some(size), Some(into)) };
            String::from_utf16_lossy(&text[..len.0 as usize])
        };
        for change in [composes("ㅎ"), composes("하"), composes("한"), types("한")] {
            if !is_told {
                break;
            }
            let what = format!("{change:?}");
            let service = AGENT.with_borrow_mut(|agent| {
                (agent.done, agent.waits) = (0, vec![change]);
                agent.service
            });
            // SAFETY: a message without anything to a window that may be gone.
            let _ = unsafe { PostMessageW(Some(service), words::THERE_IS, WPARAM(0), LPARAM(0)) };
            let is_done = comes(|agent| agent.done == 1);
            println!(
                "{:?} {what}: done {is_done}, the text is {:?}",
                begun.elapsed(),
                text()
            );
            all_well &= is_done;
        }
        all_well &= is_told && comes(|_| text() == "한");
        editor.kill().unwrap();
        editor.wait().unwrap();
    }
    assert!(all_well, "what came is said above");
}
