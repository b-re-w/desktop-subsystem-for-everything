//! Linux and macOS: libcurl. Every Mac has it, and on Linux it comes with `curl`.

use std::collections::VecDeque;
use std::ffi::{c_char, c_int, c_long, c_uint, c_void, CStr, CString};
use std::io::{self, Read};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::Duration;

use dsx_proxy::Way;

use super::{Answers, Question, Stopped};

#[cfg(target_os = "macos")]
const LIBRARIES: [&CStr; 1] = [c"/usr/lib/libcurl.4.dylib"];
/// Of Debian's two the first is the one that its `curl` uses.
#[cfg(not(target_os = "macos"))]
const LIBRARIES: [&CStr; 2] = [c"libcurl.so.4", c"libcurl-gnutls.so.4"];

// The options, as `curl.h` numbers them.
const LOW_SPEED_LIMIT: c_uint = 19;
const LOW_SPEED_TIME: c_uint = 20;
const CONNECT_TIMEOUT: c_uint = 78;
const NO_SIGNAL: c_uint = 99;
const PROXY_AUTH: c_uint = 111;
const PROTOCOLS: c_uint = 181;
const SUPPRESS_CONNECT_HEADERS: c_uint = 265;
const WRITE_DATA: c_uint = 10_001;
const URL: c_uint = 10_002;
const PROXY: c_uint = 10_004;
const PROXY_USER: c_uint = 10_006;
const RANGE: c_uint = 10_007;
const ERROR_BUFFER: c_uint = 10_010;
const USER_AGENT: c_uint = 10_018;
const HEADER_DATA: c_uint = 10_029;
const WRITE_FUNCTION: c_uint = 20_011;
const HEADER_FUNCTION: c_uint = 20_079;

const PROTOCOL_HTTP: c_long = 1;
const PROTOCOL_HTTPS: c_long = 2;
/// Every way to sign in but the one for old Internet Explorers, as `--proxy-anyauth` has it.
const ANY_AUTH: c_long = !(1 << 4);
const GLOBAL_ALL: c_long = 3;
/// `CURL_ERROR_SIZE`.
const ERROR_SIZE: usize = 256;
const FAILED_INIT: i32 = 2;

type Handle = *mut c_void;
type Take = extern "C" fn(*const c_char, usize, usize, *mut c_void) -> usize;

/// `CURLMsg`: of all of them only the end of a transfer is there.
#[repr(C)]
struct Message {
    kind: c_int,
    easy: Handle,
    result: c_int,
}

struct Library {
    easy_init: unsafe extern "C" fn() -> Handle,
    easy_setopt: unsafe extern "C" fn(Handle, c_uint, ...) -> c_int,
    easy_cleanup: unsafe extern "C" fn(Handle),
    easy_strerror: unsafe extern "C" fn(c_int) -> *const c_char,
    multi_init: unsafe extern "C" fn() -> Handle,
    multi_add: unsafe extern "C" fn(Handle, Handle) -> c_int,
    multi_remove: unsafe extern "C" fn(Handle, Handle) -> c_int,
    multi_perform: unsafe extern "C" fn(Handle, *mut c_int) -> c_int,
    multi_poll: unsafe extern "C" fn(Handle, *mut c_void, c_uint, c_int, *mut c_int) -> c_int,
    multi_read: unsafe extern "C" fn(Handle, *mut c_int) -> *mut Message,
    multi_cleanup: unsafe extern "C" fn(Handle) -> c_int,
}

/// Looks up `name` in the library `handle`.
///
/// # Safety
///
/// `T` must be the function pointer type of the symbol.
unsafe fn symbol<T: Copy>(handle: *mut c_void, name: &CStr) -> Option<T> {
    // SAFETY: a library handle dlopen returned and a NUL-terminated name.
    let address = unsafe { libc::dlsym(handle, name.as_ptr()) };
    // SAFETY: the caller names the symbol's type; a pointer is the size of a function pointer.
    (!address.is_null()).then(|| unsafe { std::mem::transmute_copy::<*mut c_void, T>(&address) })
}

impl Library {
    /// The host's libcurl, loaded once. An old one without all that is used here is none.
    fn get() -> Option<&'static Library> {
        static LIBRARY: OnceLock<Option<Library>> = OnceLock::new();
        LIBRARY.get_or_init(Library::load).as_ref()
    }

    fn load() -> Option<Library> {
        // SAFETY: names that end with a zero. The library stays loaded for the process.
        let open = |name: &&CStr| unsafe {
            libc::dlopen(name.as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL)
        };
        let handle = LIBRARIES.iter().map(open).find(|it| !it.is_null())?;
        // SAFETY: each has the type that `curl.h` and `multi.h` give it.
        unsafe {
            let library = Library {
                easy_init: symbol(handle, c"curl_easy_init")?,
                easy_setopt: symbol(handle, c"curl_easy_setopt")?,
                easy_cleanup: symbol(handle, c"curl_easy_cleanup")?,
                easy_strerror: symbol(handle, c"curl_easy_strerror")?,
                multi_init: symbol(handle, c"curl_multi_init")?,
                multi_add: symbol(handle, c"curl_multi_add_handle")?,
                multi_remove: symbol(handle, c"curl_multi_remove_handle")?,
                multi_perform: symbol(handle, c"curl_multi_perform")?,
                multi_poll: symbol(handle, c"curl_multi_poll")?,
                multi_read: symbol(handle, c"curl_multi_info_read")?,
                multi_cleanup: symbol(handle, c"curl_multi_cleanup")?,
            };
            let global: unsafe extern "C" fn(c_long) -> c_int =
                symbol(handle, c"curl_global_init")?;
            (global(GLOBAL_ALL) == 0).then_some(library)
        }
    }
}

/// What keeps the connections of the questions that were asked over it. One answer at a time uses it.
struct Multi {
    library: &'static Library,
    handle: Handle,
}

// SAFETY: libcurl takes a handle from any thread, from one at a time, and nobody shares this.
unsafe impl Send for Multi {}

impl Drop for Multi {
    fn drop(&mut self) {
        // SAFETY: made by `multi_init`, and no transfer is in it any more.
        unsafe { (self.library.multi_cleanup)(self.handle) };
    }
}

type Idle = Arc<Mutex<Vec<Multi>>>;

#[derive(Default)]
pub struct Connections {
    /// Those that nobody uses now.
    idle: Idle,
}

fn lock(idle: &Idle) -> std::sync::MutexGuard<'_, Vec<Multi>> {
    idle.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Connections {
    pub fn ask(&self, questions: Vec<Question>) -> Option<Box<dyn Answers>> {
        let library = Library::get()?;
        let multi = lock(&self.idle).pop();
        let multi = match multi {
            Some(multi) => multi,
            None => {
                // SAFETY: the library is loaded.
                let handle = unsafe { (library.multi_init)() };
                if handle.is_null() {
                    return None;
                }
                Multi { library, handle }
            }
        };
        let mut all = All {
            idle: Arc::clone(&self.idle),
            now: None,
            multi: Some(multi),
            left: questions.into(),
            ended: None,
            stopped: None,
        };
        all.next().then(|| Box::new(all) as Box<dyn Answers>)
    }

    pub fn rest(&self) {
        let ended = std::mem::take(&mut *lock(&self.idle));
        // Without the lock: each says goodbye to its server.
        drop(ended);
    }
}

/// What came and nobody read yet.
#[derive(Default)]
struct Came {
    bytes: Vec<u8>,
    read: usize,
}

extern "C" fn take(from: *const c_char, size: usize, count: usize, into: *mut c_void) -> usize {
    let length = size * count;
    if length > 0 {
        // SAFETY: libcurl calls this only within `multi_perform`, with the `Came` that it was given and as many bytes
        // as it says.
        unsafe {
            let bytes = std::slice::from_raw_parts(from.cast::<u8>(), length);
            (*into.cast::<Came>()).bytes.extend_from_slice(bytes);
        }
    }
    length
}

/// One question on its way.
struct Asks {
    easy: Handle,
    /// libcurl has the addresses of both.
    came: *mut Came,
    error: *mut [u8; ERROR_SIZE],
    url: String,
}

/// The answers of some questions, one after the other.
struct All {
    idle: Idle,
    now: Option<Asks>,
    /// There until this is dropped.
    multi: Option<Multi>,
    left: VecDeque<Question>,
    /// How the one that is on its way ended, which has more to be read.
    ended: Option<Result<(), Stopped>>,
    stopped: Option<Stopped>,
}

// SAFETY: as of `Multi`. What libcurl has the addresses of is this one's alone.
unsafe impl Send for All {}

impl Asks {
    /// `None` when libcurl does not take the question.
    fn new(library: &Library, question: &Question) -> Option<Asks> {
        // SAFETY: the library is loaded.
        let easy = unsafe { (library.easy_init)() };
        if easy.is_null() {
            return None;
        }
        let asks = Asks {
            easy,
            came: Box::into_raw(Box::default()),
            error: Box::into_raw(Box::new([0; ERROR_SIZE])),
            url: question.url.clone(),
        };
        match asks.say(library, question) {
            Some(()) => Some(asks),
            None => {
                asks.over(library);
                None
            }
        }
    }

    fn say(&self, library: &Library, question: &Question) -> Option<()> {
        // SAFETY: a number for an option that takes one, for a handle that is open.
        let number = |option: c_uint, value: c_long| unsafe {
            ((library.easy_setopt)(self.easy, option, value) == 0).then_some(())
        };
        // SAFETY: the same with a pointer that is valid until the handle is cleaned up, or that libcurl copies from.
        let pointer = |option: c_uint, value: *const c_void| unsafe {
            ((library.easy_setopt)(self.easy, option, value) == 0).then_some(())
        };
        let text = |option: c_uint, value: &str| {
            let value = CString::new(value).ok()?;
            pointer(option, value.as_ptr().cast())
        };
        let seconds = |time: Duration| c_long::try_from(time.as_secs()).unwrap_or(c_long::MAX);
        let is_https =
            (question.url.get(..8)).is_some_and(|scheme| scheme.eq_ignore_ascii_case("https://"));
        text(URL, &question.url)?;
        number(
            PROTOCOLS,
            if is_https {
                PROTOCOL_HTTPS
            } else {
                PROTOCOL_HTTP
            },
        )?;
        text(USER_AGENT, &question.agent)?;
        text(RANGE, &question.range)?;
        number(CONNECT_TIMEOUT, seconds(question.connect))?;
        number(LOW_SPEED_LIMIT, 1)?;
        number(LOW_SPEED_TIME, seconds(question.silence))?;
        // Its signals are the whole program's.
        number(NO_SIGNAL, 1)?;
        number(SUPPRESS_CONNECT_HEADERS, 1)?;
        match &question.way {
            Some(Way::Http(name, port)) => {
                text(PROXY, &format!("http://{}:{port}", in_url(name)))?;
                // The host's user, as its other programs say it, to a proxy that asks.
                text(PROXY_USER, ":")?;
                number(PROXY_AUTH, ANY_AUTH)?;
            }
            Some(Way::Socks(name, port)) => {
                text(PROXY, &format!("socks5h://{}:{port}", in_url(name)))?;
            }
            Some(Way::Direct) | None => {}
        }
        let function: Take = take;
        for (function_of, data_of) in [(WRITE_FUNCTION, WRITE_DATA), (HEADER_FUNCTION, HEADER_DATA)]
        {
            pointer(function_of, function as *const c_void)?;
            pointer(data_of, self.came.cast_const().cast())?;
        }
        pointer(ERROR_BUFFER, self.error.cast_const().cast())
    }

    fn came(&mut self) -> &mut Came {
        // SAFETY: made in `new`, and libcurl writes there only within `multi_perform`.
        unsafe { &mut *self.came }
    }

    fn stopped(&self, library: &Library, code: c_int) -> Stopped {
        // SAFETY: made in `new`; libcurl ends what it writes there with a zero, as it does each of its own texts.
        let said = unsafe {
            let own = CStr::from_bytes_until_nul(&*self.error).unwrap_or_default();
            match own.is_empty() {
                true => CStr::from_ptr((library.easy_strerror)(code)),
                false => own,
            }
        };
        Stopped {
            why: format!("{}: {}", self.url, said.to_string_lossy()),
            code,
        }
    }

    /// The handle is in no `Multi` any more.
    fn over(self, library: &Library) {
        // SAFETY: each was made in `new`, and nothing has them once the handle is cleaned up.
        unsafe {
            (library.easy_cleanup)(self.easy);
            drop(Box::from_raw(self.came));
            drop(Box::from_raw(self.error));
        }
    }
}

/// An address of the sixth version of the protocol stands in brackets in a URL.
fn in_url(name: &str) -> String {
    match name.contains(':') && !name.starts_with('[') {
        true => format!("[{name}]"),
        false => name.to_owned(),
    }
}

impl All {
    fn multi(&self) -> &Multi {
        self.multi.as_ref().expect("it is there until the drop")
    }

    /// Asks the next question. False when there is none, or when libcurl does not take it.
    fn next(&mut self) -> bool {
        let Some(question) = self.left.pop_front() else {
            return false;
        };
        let (library, multi) = (self.multi().library, self.multi().handle);
        let Some(asks) = Asks::new(library, &question) else {
            self.fail(&question.url);
            return false;
        };
        // SAFETY: both are open, and the first is in no other.
        if unsafe { (library.multi_add)(multi, asks.easy) } != 0 {
            asks.over(library);
            self.fail(&question.url);
            return false;
        }
        self.now = Some(asks);
        true
    }

    fn fail(&mut self, url: &str) {
        self.left.clear();
        self.stopped = Some(Stopped {
            why: format!("{url}: libcurl does not take the question"),
            code: FAILED_INIT,
        });
    }

    /// The question that is on its way is over. The connection stays when its answer came whole.
    fn over(&mut self) {
        if let Some(asks) = self.now.take() {
            let (library, multi) = (self.multi().library, self.multi().handle);
            // SAFETY: it was added to this one.
            unsafe { (library.multi_remove)(multi, asks.easy) };
            asks.over(library);
        }
    }

    /// Sleeps until something came or the answer ended, with how it did.
    fn go_on(&mut self) -> Option<Result<(), Stopped>> {
        let (library, multi) = (self.multi().library, self.multi().handle);
        let asks = self.now.as_mut()?;
        loop {
            let (mut runs, mut left) = (0, 0);
            // SAFETY: the handle is open, and the numbers are written to.
            let mut code = unsafe { (library.multi_perform)(multi, &mut runs) };
            // SAFETY: the same. A message is there until the next call.
            let message = unsafe { (library.multi_read)(multi, &mut left).as_ref() };
            if let Some(message) = message {
                return Some(match message.result {
                    0 => Ok(()),
                    result => Err(asks.stopped(library, result)),
                });
            }
            if !asks.came().bytes.is_empty() {
                return None;
            }
            if code == 0 {
                // It returns for each word of the server's, and by itself when that may be silent no longer.
                // SAFETY: the handle is open, and there is no other to wait for.
                code = unsafe {
                    let nobody = std::ptr::null_mut();
                    (library.multi_poll)(multi, nobody, 0, c_int::MAX, std::ptr::null_mut())
                };
            }
            if code != 0 {
                let why = format!("{}: libcurl does not go on ({code})", asks.url);
                return Some(Err(Stopped {
                    why,
                    code: FAILED_INIT,
                }));
            }
        }
    }
}

impl All {
    /// Goes on when nothing is here that nobody read.
    fn step(&mut self) {
        match self.ended.take() {
            None => self.ended = self.go_on(),
            Some(Ok(())) => {
                self.over();
                self.next();
            }
            Some(Err(stopped)) => {
                self.over();
                self.left.clear();
                self.stopped = Some(stopped);
            }
        }
    }
}

impl Read for All {
    fn read(&mut self, into: &mut [u8]) -> io::Result<usize> {
        // Why it ended early is for `end` to say, as `curl` does beside what it writes.
        while let Some(asks) = &mut self.now {
            let came = asks.came();
            let new = &came.bytes[came.read..];
            if new.is_empty() {
                self.step();
                continue;
            }
            let length = new.len().min(into.len());
            into[..length].copy_from_slice(&new[..length]);
            came.read += length;
            if came.read == came.bytes.len() {
                came.bytes.clear();
                came.read = 0;
            }
            return Ok(length);
        }
        Ok(0)
    }
}

impl Answers for All {
    fn end(&mut self) -> Result<(), Stopped> {
        while let Some(asks) = &mut self.now {
            let came = asks.came();
            came.bytes.clear();
            came.read = 0;
            self.step();
        }
        self.stopped.clone().map_or(Ok(()), Err)
    }
}

impl Drop for All {
    fn drop(&mut self) {
        self.over();
        if let Some(multi) = self.multi.take() {
            lock(&self.idle).push(multi);
        }
    }
}
