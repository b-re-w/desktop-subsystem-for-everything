//! The text service in one thread of an app: what Windows calls, and the window by which the agent reaches it.
//!
//! Text comes by way of the agent and keys by way of the guest's keyboard, and an app is to have both in the order in which
//! the user made them. So nothing is put into the app while a key waits that it did not take yet. The host for its part
//! holds the next key back until it hears that the text is there ([`words::DONE`]).

use std::cell::{Cell, RefCell};
use std::ffi::c_void;
use std::rc::Rc;
use std::sync::OnceLock;

use windows::core::{implement, w, IUnknown, Interface, Ref, Result, BOOL, GUID, HRESULT, PCWSTR};
use windows::Win32::Foundation::{
    CLASS_E_CLASSNOTAVAILABLE, CLASS_E_NOAGGREGATION, E_INVALIDARG, E_POINTER, HINSTANCE, HWND,
    LPARAM, LRESULT, S_FALSE, WPARAM,
};
use windows::Win32::System::Com::{
    CoCreateInstance, IClassFactory, IClassFactory_Impl, CLSCTX_INPROC_SERVER,
};
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::System::LibraryLoader::{
    GetModuleHandleExW, GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS,
    GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetFocus, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYBD_EVENT_FLAGS,
    KEYEVENTF_KEYUP, VIRTUAL_KEY,
};
use windows::Win32::UI::TextServices::*;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, FindWindowExW, GetQueueStatus, IsWindow,
    PeekMessageW, PostMessageW, RegisterClassW, SendMessageTimeoutW, HWND_MESSAGE, MSG,
    PM_NOREMOVE, PM_QS_POSTMESSAGE, QS_KEY, SMTO_ABORTIFHUNG, WINDOW_EX_STYLE, WINDOW_STYLE,
    WM_CHAR, WM_COPYDATA, WNDCLASSW,
};

use crate::editor::{read, window, Composed};
use crate::looks::{self, COMPOSED};
use crate::register::SERVICE;
use crate::words::{self, Change, Editor};

/// How long the agent has for what it is told. It does nothing with it but keep it.
const AGENT_ANSWERS: u32 = 1000;

/// The place where the user types, and what hears of its changes.
struct Watched {
    context: ITfContext,
    hears: Vec<(ITfSource, u32)>,
}

impl Drop for Watched {
    fn drop(&mut self) {
        for (source, cookie) in &self.hears {
            // SAFETY: what this was told when it began to hear.
            let _ = unsafe { source.UnadviseSink(*cookie) };
        }
    }
}

/// The service in this thread.
#[derive(Default)]
struct Thread {
    manager: RefCell<Option<ITfThreadMgr>>,
    manager_hears: Cell<u32>,
    client: Cell<u32>,
    window: Cell<HWND>,
    agent: Cell<HWND>,
    watched: RefCell<Option<Watched>>,
    composed: RefCell<Composed>,
    /// Windows' number for how it is shown.
    look: Cell<u32>,
    waits: RefCell<Vec<Change>>,
    /// The app was asked for a session and did not grant it yet: one that changes, and one that reads.
    changes: Cell<bool>,
    reads: Cell<bool>,
    /// There was more for it while it waited for the one that changes.
    more: Cell<bool>,
    /// A key of this one's own stands behind those that the app did not take yet.
    stands: Cell<bool>,
    /// Why the last change that could not be done was not.
    why: RefCell<String>,
    told: RefCell<Editor>,
}

thread_local! {
    static HERE: RefCell<Option<Rc<Thread>>> = const { RefCell::new(None) };
}

fn module() -> HINSTANCE {
    static MODULE: OnceLock<usize> = OnceLock::new();
    let module = *MODULE.get_or_init(|| {
        let mut module = Default::default();
        let how =
            GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT;
        // SAFETY: an address inside of this library, and a place for the handle.
        let _ = unsafe { GetModuleHandleExW(how, PCWSTR(module_at as *const u16), &mut module) };
        module.0 as usize
    });
    HINSTANCE(module as *mut c_void)
}

fn module_at() {}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

type Work = Box<dyn FnOnce(u32)>;

/// A session of the app's text, in which `work` is done once the app grants it.
#[implement(ITfEditSession)]
struct Session(RefCell<Option<Work>>);

impl ITfEditSession_Impl for Session_Impl {
    fn DoEditSession(&self, ec: u32) -> Result<()> {
        let work = self.0.borrow_mut().take();
        if let Some(work) = work {
            work(ec);
        }
        Ok(())
    }
}

/// What Windows tells the service of the app's text.
#[implement(
    ITfThreadMgrEventSink,
    ITfTextEditSink,
    ITfTextLayoutSink,
    ITfKeyEventSink,
    ITfCompositionSink
)]
struct Hears(Rc<Thread>);

impl Thread {
    /// Begins, for the client `client` of `manager`.
    fn begin(self: &Rc<Self>, manager: &ITfThreadMgr, client: u32) -> Result<()> {
        let (class, text) = (wide(words::SERVICE), w!("DSW"));
        // SAFETY: a class with a function of this library's, and a window of it that nobody sees.
        unsafe {
            // A thread before this one may have it registered already.
            RegisterClassW(&WNDCLASSW {
                lpfnWndProc: Some(heard),
                hInstance: module(),
                lpszClassName: PCWSTR(class.as_ptr()),
                ..WNDCLASSW::default()
            });
            self.window.set(CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                PCWSTR(class.as_ptr()),
                text,
                WINDOW_STYLE::default(),
                0,
                0,
                0,
                0,
                Some(HWND_MESSAGE),
                None,
                Some(module()),
                None,
            )?);
        }
        self.client.set(client);
        *self.manager.borrow_mut() = Some(manager.clone());
        HERE.with(|here| *here.borrow_mut() = Some(Rc::clone(self)));
        // SAFETY: Windows' own objects, on their thread.
        unsafe {
            let source: ITfSource = manager.cast()?;
            let hears: IUnknown = Hears(Rc::clone(self)).into();
            self.manager_hears
                .set(source.AdviseSink(&ITfThreadMgrEventSink::IID, &hears)?);
            // By it is known when a key was taken. Without it text only never waits for one.
            let keys: ITfKeystrokeMgr = manager.cast()?;
            let hears: ITfKeyEventSink = Hears(Rc::clone(self)).into();
            let _ = keys.AdviseKeyEventSink(client, &hears, true);
            let names: Result<ITfCategoryMgr> =
                CoCreateInstance(&CLSID_TF_CategoryMgr, None, CLSCTX_INPROC_SERVER);
            let look = names.and_then(|names| names.RegisterGUID(&COMPOSED));
            self.look.set(look.unwrap_or(0));
        }
        self.follow();
        Ok(())
    }

    fn end(&self) {
        self.composed.borrow_mut().is_over();
        self.watched.borrow_mut().take();
        if let Some(manager) = self.manager.borrow_mut().take() {
            // SAFETY: what was begun above.
            unsafe {
                if let Ok(source) = manager.cast::<ITfSource>() {
                    let _ = source.UnadviseSink(self.manager_hears.get());
                }
                if let Ok(keys) = manager.cast::<ITfKeystrokeMgr>() {
                    let _ = keys.UnadviseKeyEventSink(self.client.get());
                }
            }
        }
        // SAFETY: this one's own window.
        let _ = unsafe { DestroyWindow(self.window.take()) };
        let _ = HERE.try_with(|here| here.borrow_mut().take());
    }

    /// The user types somewhere else now, or nowhere.
    fn follow(self: &Rc<Self>) {
        let manager = self.manager.borrow().clone();
        // SAFETY: Windows' own objects, on their thread.
        let context = manager.and_then(|manager| unsafe { manager.GetFocus().ok()?.GetTop().ok() });
        let is_same = match (&*self.watched.borrow(), &context) {
            (Some(watched), Some(context)) => watched.context == *context,
            (None, None) => true,
            _ => false,
        };
        if !is_same {
            let watched = context.map(|context| {
                let mut hears = Vec::new();
                for what in [ITfTextEditSink::IID, ITfTextLayoutSink::IID] {
                    let sink: IUnknown = Hears(Rc::clone(self)).into();
                    // SAFETY: as above. An app that tells of no change is only read when the user comes.
                    let heard = unsafe {
                        let source = context.cast::<ITfSource>();
                        source.and_then(|source| Ok((source.AdviseSink(&what, &sink)?, source)))
                    };
                    hears.extend(heard.ok().map(|(cookie, source)| (source, cookie)));
                }
                Watched { context, hears }
            });
            let before = std::mem::replace(&mut *self.watched.borrow_mut(), watched);
            drop(before);
            self.reads.set(false);
            // Keys that waited may have gone elsewhere.
            self.stands.set(false);
        }
        self.look_at_it();
        self.goes_on();
    }

    fn context(&self) -> Option<ITfContext> {
        let watched = self.watched.borrow();
        watched.as_ref().map(|watched| watched.context.clone())
    }

    /// Asks the app for a session, at once where it can be and later where not. False when there will be none.
    fn session(
        &self,
        context: &ITfContext,
        how: TF_CONTEXT_EDIT_CONTEXT_FLAGS,
        work: Work,
    ) -> bool {
        let session: ITfEditSession = Session(RefCell::new(Some(work))).into();
        let client = self.client.get();
        let ask = |when: TF_CONTEXT_EDIT_CONTEXT_FLAGS| {
            // SAFETY: Windows' own object, on its thread. It keeps the session as long as it needs it.
            let asked = unsafe { context.RequestEditSession(client, &session, how | when) };
            asked.is_ok_and(|granted| granted.is_ok())
        };
        ask(TF_ES_SYNC) || ask(TF_ES_ASYNC)
    }

    /// Tells the agent of the place where the user types, as it is now.
    fn look_at_it(self: &Rc<Self>) {
        let Some(context) = self.context() else {
            // SAFETY: a question about this thread.
            if !unsafe { GetFocus() }.is_invalid() {
                self.tell(Editor {
                    window: window(None),
                    ..Editor::default()
                });
            }
            return;
        };
        if self.reads.replace(true) {
            return;
        }
        let (own, of) = (Rc::clone(self), context.clone());
        let work = Box::new(move |ec| {
            own.reads.set(false);
            own.reads_it(ec, &of);
        });
        if !self.session(&context, TF_ES_READ, work) {
            self.reads.set(false);
        }
    }

    fn reads_it(&self, ec: u32, context: &ITfContext) {
        // A change that is under way is told of when it is done.
        let Ok(composed) = self.composed.try_borrow() else {
            return;
        };
        if let Ok(editor) = read(ec, context, &composed) {
            drop(composed);
            self.tell(editor);
        }
    }

    fn tell(&self, editor: Editor) {
        // Another agent knows nothing of what the one before was told.
        self.agent();
        if *self.told.borrow() == editor {
            return;
        }
        if self.say(words::EDITOR, &editor.bytes()) {
            *self.told.borrow_mut() = editor;
        }
    }

    /// The agent's window. It may have begun after this, or be another one since.
    fn agent(&self) -> Option<HWND> {
        let class = wide(words::AGENT);
        // SAFETY: a name that ends with a zero, and a window that may be gone.
        unsafe {
            if !IsWindow(Some(self.agent.get())).as_bool() {
                let found = FindWindowExW(Some(HWND_MESSAGE), None, PCWSTR(class.as_ptr()), None);
                self.agent.set(found.unwrap_or_default());
                *self.told.borrow_mut() = Editor::default();
            }
        }
        Some(self.agent.get()).filter(|agent| !agent.is_invalid())
    }

    fn send(&self, what: u32, one: WPARAM, other: LPARAM) -> bool {
        let Some(agent) = self.agent() else {
            return false;
        };
        let how = SMTO_ABORTIFHUNG;
        // SAFETY: what is given is there until the agent has answered, or never will.
        let done =
            unsafe { SendMessageTimeoutW(agent, what, one, other, how, AGENT_ANSWERS, None) };
        done.0 != 0
    }

    fn say(&self, what: usize, bytes: &[u8]) -> bool {
        let data = COPYDATASTRUCT {
            dwData: what,
            cbData: bytes.len() as u32,
            lpData: bytes.as_ptr() as *mut c_void,
        };
        let own = WPARAM(self.window.get().0 as usize);
        self.send(WM_COPYDATA, own, LPARAM(&raw const data as isize))
    }

    /// Whether a key waits that the app did not take yet, or a letter that one made.
    fn has_key(&self) -> bool {
        let mut message = MSG::default();
        // SAFETY: questions about this thread's messages, and a place for one that stays where it is.
        unsafe {
            let waits = GetQueueStatus(QS_KEY) >> 16;
            if waits & QS_KEY.0 != 0 {
                return true;
            }
            let how = PM_NOREMOVE | PM_QS_POSTMESSAGE;
            let is_letter = PeekMessageW(&mut message, None, WM_CHAR, WM_CHAR, how).as_bool();
            if is_letter {
                // Behind it, as that is there already.
                self.come_again();
            }
            is_letter
        }
    }

    fn come_again(&self) {
        // SAFETY: a message without anything to this one's own window.
        let _ = unsafe {
            PostMessageW(
                Some(self.window.get()),
                words::THERE_IS,
                WPARAM(0),
                LPARAM(0),
            )
        };
    }

    /// Takes the text that the agent has, and puts it into the app.
    fn goes_on(self: &Rc<Self>) {
        if !self.has_key() {
            return self.takes();
        }
        // An app of the older way says nothing of most keys that it takes, so one of this one's own goes behind them.
        if !self.stands.replace(true) {
            let does = |how| INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 {
                    ki: KEYBDINPUT {
                        wVk: VIRTUAL_KEY(words::KEY),
                        dwFlags: how,
                        ..KEYBDINPUT::default()
                    },
                },
            };
            let both = [does(KEYBD_EVENT_FLAGS(0)), does(KEYEVENTF_KEYUP)];
            // SAFETY: as many keys as said, of the size said.
            if unsafe { SendInput(&both, size_of::<INPUT>() as i32) } == 0 {
                self.stands.set(false);
            }
        }
    }

    /// As that, behind every key that waits.
    fn takes(self: &Rc<Self>) {
        if self.changes.get() {
            self.more.set(true);
            return;
        }
        // What there is comes while this waits for the answer.
        self.send(words::ASKS, WPARAM(self.window.get().0 as usize), LPARAM(0));
        let all = std::mem::take(&mut *self.waits.borrow_mut());
        if all.is_empty() {
            return;
        }
        let count = all.len() as u32;
        let Some(context) = self.context() else {
            return self.is_done(count);
        };
        probe(&self.manager.borrow().clone().unwrap(), self.client.get());
        self.changes.set(true);
        let (own, of) = (Rc::clone(self), context.clone());
        let work = Box::new(move |ec| {
            let sink: ITfCompositionSink = Hears(Rc::clone(&own)).into();
            for change in &all {
                let mut composed = own.composed.borrow_mut();
                // An app that takes no text now has none put into it, and the rest may be of another kind.
                let done = composed.change(ec, &of, &sink, own.look.get(), change);
                drop(composed);
                if let Err(why) = done {
                    own.cannot(&format!("the app does not take it: {:#010x}", why.code().0));
                }
            }
            own.changes.set(false);
            own.is_done(count);
            if own.more.take() {
                own.come_again();
            }
        });
        if !self.session(&context, TF_ES_READWRITE, work) {
            self.changes.set(false);
            self.cannot("the app grants no session for a change");
            self.is_done(count);
        }
        self.look_at_it();
    }

    /// Says why a change cannot be done, and the same only once. What it was is not said.
    fn cannot(&self, why: &str) {
        if self.why.replace(why.to_owned()) != why {
            self.say(words::WHY, why.as_bytes());
        }
    }

    /// So many changes were done, or cannot be.
    fn is_done(&self, count: u32) {
        self.say(words::DONE, &count.to_le_bytes());
    }
}

/// What one test tries, which an app that it opened is told of by its environment.
fn probe(manager: &ITfThreadMgr, client: u32) {
    use windows::Win32::UI::Input::Ime::*;
    use windows::Win32::UI::Input::KeyboardAndMouse::*;
    use windows::Win32::UI::WindowsAndMessaging::*;
    thread_local!(static DONE: Cell<bool> = const { Cell::new(false) });
    if DONE.replace(true) {
        return;
    }
    let Ok(way) = std::env::var("DSW_TEST_WAY") else {
        return;
    };
    // SAFETY: this thread's own windows and contexts.
    unsafe {
        let focus = GetFocus();
        let older = ImmGetContext(focus);
        match &*way {
            "focus" => {
                let _ = SetFocus(None);
                let _ = SetFocus(Some(focus));
            }
            "context" => {
                SendMessageW(
                    focus,
                    WM_IME_SETCONTEXT,
                    Some(WPARAM(0)),
                    Some(LPARAM(0xc000_000f)),
                );
                SendMessageW(
                    focus,
                    WM_IME_SETCONTEXT,
                    Some(WPARAM(1)),
                    Some(LPARAM(0xc000_000f)),
                );
            }
            "open" => {
                let all: ITfCompartmentMgr = manager.cast().unwrap();
                let open = all
                    .GetCompartment(&GUID_COMPARTMENT_KEYBOARD_OPENCLOSE)
                    .unwrap();
                let value = windows::Win32::System::Variant::VARIANT::from(1i32);
                let _ = open.SetValue(client, &value);
            }
            "older open" => {
                let _ = ImmSetOpenStatus(older, true);
            }
            "associate" => {
                let before = ImmAssociateContext(focus, HIMC::default());
                ImmAssociateContext(focus, before);
            }
            "layout" => {
                let _ = ActivateKeyboardLayout(GetKeyboardLayout(0), KLF_SETFORPROCESS);
            }
            "place" => {
                let form = COMPOSITIONFORM {
                    dwStyle: CFS_POINT,
                    ..Default::default()
                };
                let _ = ImmSetCompositionWindow(older, &form);
            }
            _ => {}
        }
        let _ = ImmReleaseContext(focus, older);
    }
}

unsafe extern "system" fn heard(window: HWND, what: u32, one: WPARAM, other: LPARAM) -> LRESULT {
    let here = HERE.try_with(|here| here.borrow().clone()).ok().flatten();
    match (what, here) {
        (words::THERE_IS, Some(here)) => {
            here.goes_on();
            LRESULT(0)
        }
        (WM_COPYDATA, Some(here)) => {
            // SAFETY: with this message Windows gives such a structure, and the bytes that it says.
            let bytes = unsafe {
                let data = &*(other.0 as *const COPYDATASTRUCT);
                let is_text = data.dwData == words::TEXT && !data.lpData.is_null();
                is_text.then(|| {
                    std::slice::from_raw_parts(data.lpData.cast::<u8>(), data.cbData as usize)
                })
            };
            let change = bytes.and_then(Change::read);
            let is_change = change.is_some();
            here.waits.borrow_mut().extend(change);
            LRESULT(is_change.into())
        }
        // SAFETY: what Windows gave, handed on.
        _ => unsafe { DefWindowProcW(window, what, one, other) },
    }
}

impl ITfThreadMgrEventSink_Impl for Hears_Impl {
    fn OnInitDocumentMgr(&self, _: Ref<ITfDocumentMgr>) -> Result<()> {
        Ok(())
    }

    fn OnUninitDocumentMgr(&self, _: Ref<ITfDocumentMgr>) -> Result<()> {
        Ok(())
    }

    fn OnSetFocus(&self, _: Ref<ITfDocumentMgr>, _: Ref<ITfDocumentMgr>) -> Result<()> {
        self.0.follow();
        Ok(())
    }

    fn OnPushContext(&self, _: Ref<ITfContext>) -> Result<()> {
        self.0.follow();
        Ok(())
    }

    fn OnPopContext(&self, _: Ref<ITfContext>) -> Result<()> {
        self.0.follow();
        Ok(())
    }
}

impl ITfTextEditSink_Impl for Hears_Impl {
    fn OnEndEdit(&self, context: Ref<ITfContext>, ec: u32, _: Ref<ITfEditRecord>) -> Result<()> {
        self.0.reads_it(ec, context.ok()?);
        Ok(())
    }
}

impl ITfTextLayoutSink_Impl for Hears_Impl {
    fn OnLayoutChange(
        &self,
        _: Ref<ITfContext>,
        code: TfLayoutCode,
        _: Ref<ITfContextView>,
    ) -> Result<()> {
        if code != TF_LC_DESTROY {
            self.0.look_at_it();
        }
        Ok(())
    }
}

/// No key is this one's but the one that says that there is text. Each is heard of so that text goes on behind it.
impl ITfKeyEventSink_Impl for Hears_Impl {
    fn OnSetFocus(&self, _: BOOL) -> Result<()> {
        Ok(())
    }

    fn OnTestKeyDown(&self, _: Ref<ITfContext>, key: WPARAM, _: LPARAM) -> Result<BOOL> {
        let is_ours = key.0 == usize::from(words::KEY);
        if !is_ours {
            self.0.come_again();
        }
        Ok(is_ours.into())
    }

    fn OnTestKeyUp(&self, _: Ref<ITfContext>, key: WPARAM, _: LPARAM) -> Result<BOOL> {
        let is_ours = key.0 == usize::from(words::KEY);
        if !is_ours {
            self.0.come_again();
        }
        Ok(is_ours.into())
    }

    fn OnKeyDown(&self, _: Ref<ITfContext>, key: WPARAM, _: LPARAM) -> Result<BOOL> {
        let is_ours = key.0 == usize::from(words::KEY);
        if is_ours {
            // Every key before this one was taken.
            self.0.stands.set(false);
            self.0.takes();
        }
        Ok(is_ours.into())
    }

    fn OnKeyUp(&self, _: Ref<ITfContext>, key: WPARAM, _: LPARAM) -> Result<BOOL> {
        Ok((key.0 == usize::from(words::KEY)).into())
    }

    fn OnPreservedKey(&self, _: Ref<ITfContext>, _: *const GUID) -> Result<BOOL> {
        Ok(false.into())
    }
}

impl ITfCompositionSink_Impl for Hears_Impl {
    fn OnCompositionTerminated(&self, _: u32, _: Ref<ITfComposition>) -> Result<()> {
        // The app ends one in the middle of a change as well, and that one hears of it by its own error.
        if let Ok(mut composed) = self.0.composed.try_borrow_mut() {
            composed.is_over();
        }
        self.0.look_at_it();
        Ok(())
    }
}

/// The service, as Windows makes one for each thread.
#[implement(ITfTextInputProcessorEx, ITfDisplayAttributeProvider)]
#[derive(Default)]
struct Service(RefCell<Option<Rc<Thread>>>);

impl ITfTextInputProcessor_Impl for Service_Impl {
    fn Activate(&self, manager: Ref<ITfThreadMgr>, client: u32) -> Result<()> {
        self.ActivateEx(manager, client, 0)
    }

    fn Deactivate(&self) -> Result<()> {
        if let Some(thread) = self.0.borrow_mut().take() {
            thread.end();
        }
        Ok(())
    }
}

impl ITfTextInputProcessorEx_Impl for Service_Impl {
    fn ActivateEx(&self, manager: Ref<ITfThreadMgr>, client: u32, _: u32) -> Result<()> {
        let thread = Rc::new(Thread::default());
        let begun = thread.begin(manager.ok()?, client);
        if begun.is_err() {
            thread.end();
        }
        *self.0.borrow_mut() = begun.is_ok().then_some(thread);
        begun
    }
}

impl ITfDisplayAttributeProvider_Impl for Service_Impl {
    fn EnumDisplayAttributeInfo(&self) -> Result<IEnumTfDisplayAttributeInfo> {
        Ok(looks::All::default().into())
    }

    fn GetDisplayAttributeInfo(&self, name: *const GUID) -> Result<ITfDisplayAttributeInfo> {
        // SAFETY: a name that Windows gives, or none.
        match unsafe { name.as_ref() } {
            Some(name) if *name == COMPOSED => Ok(looks::Composed.into()),
            _ => Err(E_INVALIDARG.into()),
        }
    }
}

/// The service for one thread, for whoever gives it to Windows without the settings that name it.
pub fn service() -> ITfTextInputProcessorEx {
    Service::default().into()
}

#[implement(IClassFactory)]
struct Makes;

impl IClassFactory_Impl for Makes_Impl {
    fn CreateInstance(
        &self,
        outer: Ref<IUnknown>,
        what: *const GUID,
        into: *mut *mut c_void,
    ) -> Result<()> {
        if into.is_null() || what.is_null() {
            return Err(E_POINTER.into());
        }
        if outer.is_some() {
            return Err(CLASS_E_NOAGGREGATION.into());
        }
        let made = service();
        // SAFETY: a name and a place that Windows gives.
        unsafe { made.query(what, into).ok() }
    }

    fn LockServer(&self, _: BOOL) -> Result<()> {
        Ok(())
    }
}

/// What Windows asks this library for.
///
/// # Safety
///
/// The names and the place are Windows' own, as it gives them to any library of this kind.
#[no_mangle]
unsafe extern "system" fn DllGetClassObject(
    class: *const GUID,
    what: *const GUID,
    into: *mut *mut c_void,
) -> HRESULT {
    if class.is_null() || what.is_null() || into.is_null() {
        return E_POINTER;
    }
    // SAFETY: as the caller says.
    unsafe {
        *into = std::ptr::null_mut();
        if *class != SERVICE {
            return CLASS_E_CLASSNOTAVAILABLE;
        }
        let makes: IClassFactory = Makes.into();
        makes.query(what, into)
    }
}

/// It stays as long as the app: its windows' class and its objects are in use until then.
#[no_mangle]
extern "system" fn DllCanUnloadNow() -> HRESULT {
    S_FALSE
}
