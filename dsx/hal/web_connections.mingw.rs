//! Windows: WinHTTP. All requests of one session share its connections, and those to a server that speaks HTTP/2 one.

use std::collections::VecDeque;
use std::ffi::c_void;
use std::io::{self, Read};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use dsx_proxy::Way;
use windows_sys::Win32::Foundation::GetLastError;
use windows_sys::Win32::Networking::WinHttp::*;

use super::{Answers, Question, Stopped};

// What `curl` ends with, by its numbers.
const NOT_STARTED: i32 = 2;
const NO_NAME: i32 = 6;
const NOT_REACHED: i32 = 7;
const CUT_OFF: i32 = 18;
const TIMED_OUT: i32 = 28;
const NO_KEYS: i32 = 35;
const LOST: i32 = 56;
const NOT_TRUSTED: i32 = 60;

/// What names a proxy in the environment, which `curl` follows and WinHTTP does not.
const NAMES: [&str; 6] = [
    "https_proxy",
    "HTTPS_PROXY",
    "http_proxy",
    "HTTP_PROXY",
    "all_proxy",
    "ALL_PROXY",
];

struct Handle(*mut c_void);

// SAFETY: WinHTTP takes its handles from any thread.
unsafe impl Send for Handle {}
// SAFETY: the same, and from several at once.
unsafe impl Sync for Handle {}

impl Handle {
    fn new(handle: *mut c_void) -> Result<Self, u32> {
        match handle.is_null() {
            // SAFETY: only reads the thread's last error.
            true => Err(unsafe { GetLastError() }),
            false => Ok(Self(handle)),
        }
    }

    fn set<T>(&self, option: u32, value: &T) -> Result<(), u32> {
        // SAFETY: the handle is open, and the value as long as is said.
        done(unsafe {
            WinHttpSetOption(
                self.0,
                option,
                std::ptr::from_ref(value).cast(),
                size_of::<T>() as u32,
            )
        })
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: open until now.
        unsafe { WinHttpCloseHandle(self.0) };
    }
}

fn done(answer: i32) -> Result<(), u32> {
    match answer {
        // SAFETY: only reads the thread's last error.
        0 => Err(unsafe { GetLastError() }),
        _ => Ok(()),
    }
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

#[derive(Default)]
pub struct Connections {
    session: Mutex<Option<Arc<Handle>>>,
    /// A proxy wants to know the user, which is for `curl` to answer.
    is_asked: AtomicBool,
}

impl Connections {
    fn session(&self) -> Option<Arc<Handle>> {
        let mut session = self.session.lock().unwrap_or_else(PoisonError::into_inner);
        if session.is_none() {
            let nothing = std::ptr::null();
            // SAFETY: no name, which each request says, and no proxy, which each has its own of.
            let new =
                unsafe { WinHttpOpen(nothing, WINHTTP_ACCESS_TYPE_NO_PROXY, nothing, nothing, 0) };
            let new = Handle::new(new).ok()?;
            // A Windows without it speaks HTTP/1.1.
            let _ = new.set(
                WINHTTP_OPTION_ENABLE_HTTP_PROTOCOL,
                &WINHTTP_PROTOCOL_FLAG_HTTP2,
            );
            // Else the connections are this process's, and stay for minutes after the session was closed. A Windows
            // without it keeps them so.
            let _ = new.set(WINHTTP_OPTION_DISABLE_GLOBAL_POOLING, &1i32);
            *session = Some(Arc::new(new));
        }
        session.clone()
    }

    pub fn ask(&self, questions: Vec<Question>) -> Option<Box<dyn Answers>> {
        let may_ask = |question: &Question| match question.way {
            Some(Way::Direct) => !NAMES.iter().any(|name| std::env::var_os(name).is_some()),
            Some(Way::Http(..)) => true,
            Some(Way::Socks(..)) | None => false,
        };
        if self.is_asked.load(Ordering::Relaxed) || !questions.iter().all(may_ask) {
            return None;
        }
        let mut all = All {
            session: self.session()?,
            now: None,
            left: questions.into(),
            stopped: None,
        };
        all.next();
        if all.now.as_ref().is_some_and(|one| one.status == 407) {
            self.is_asked.store(true, Ordering::Relaxed);
            return None;
        }
        // One that this Windows does not take, `curl` may.
        let is_taken = all
            .stopped
            .as_ref()
            .is_none_or(|why| why.code != NOT_STARTED);
        is_taken.then(|| Box::new(all) as Box<dyn Answers>)
    }

    pub fn rest(&self) {
        self.is_asked.store(false, Ordering::Relaxed);
        let session = self
            .session
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        // Without the lock. An answer that is still read has the session until its end.
        drop(session);
    }
}

/// One question, whose answer began.
struct Asks {
    request: Handle,
    _server: Handle,
    status: u32,
    /// The answer's head, and how much of it was read.
    head: Vec<u8>,
    read: usize,
    /// How much of the body is still to come, where the server said how long it is.
    left: Option<u64>,
}

/// Why a question has no answer.
enum Why {
    Error(u32),
    /// The address is none that this can ask.
    Address,
}

impl From<u32> for Why {
    fn from(error: u32) -> Why {
        Why::Error(error)
    }
}

/// The server, its port and what is asked of it.
fn parts(url: &str) -> Option<(bool, &str, u16, String)> {
    let (scheme, rest) = url.split_once("://")?;
    let is_https = scheme.eq_ignore_ascii_case("https");
    if (!is_https && !scheme.eq_ignore_ascii_case("http")) || url.contains(char::is_control) {
        return None;
    }
    let rest = rest.split('#').next()?;
    let (server, path) = rest.split_at(rest.find(['/', '?']).unwrap_or(rest.len()));
    let path = match path.starts_with('/') {
        true => path.to_owned(),
        false => format!("/{path}"),
    };
    let (name, port) = match server.rsplit_once(':') {
        Some((name, port)) if !port.ends_with(']') => (name, port.parse().ok()?),
        _ => (server, if is_https { 443 } else { 80 }),
    };
    // Not one with a user's name and password.
    (!name.is_empty() && !name.contains('@')).then_some((is_https, name, port, path))
}

impl Asks {
    fn begin(session: &Handle, question: &Question) -> Result<Asks, Why> {
        let (is_https, name, port, path) = parts(&question.url).ok_or(Why::Address)?;
        if question.agent.contains(char::is_control) || question.range.contains(char::is_control) {
            return Err(Why::Address);
        }
        // SAFETY: the session is open, and the name ends with a zero.
        let server =
            Handle::new(unsafe { WinHttpConnect(session.0, wide(name).as_ptr(), port, 0) })?;
        let nothing = std::ptr::null();
        let how = WINHTTP_FLAG_ESCAPE_DISABLE | if is_https { WINHTTP_FLAG_SECURE } else { 0 };
        // SAFETY: the server's handle is open, and the texts end with a zero.
        let request = Handle::new(unsafe {
            WinHttpOpenRequest(
                server.0,
                nothing,
                wide(&path).as_ptr(),
                nothing,
                nothing,
                std::ptr::null(),
                how,
            )
        })?;
        let time = |time: Duration| i32::try_from(time.as_millis()).unwrap_or(i32::MAX);
        let (connect, silence) = (time(question.connect), time(question.silence));
        // SAFETY: the handle is open.
        done(unsafe { WinHttpSetTimeouts(request.0, connect, connect, silence, silence) })?;
        // Who asked decides where to go on, and nothing is sent that it did not say.
        request.set(
            WINHTTP_OPTION_DISABLE_FEATURE,
            &(WINHTTP_DISABLE_COOKIES | WINHTTP_DISABLE_REDIRECTS | WINHTTP_DISABLE_AUTHENTICATION),
        )?;
        if is_https {
            // As `--ssl-revoke-best-effort`: a certificate that was withdrawn is refused, and one is taken where nobody
            // answers whether it was.
            request.set(
                WINHTTP_OPTION_ENABLE_FEATURE,
                &WINHTTP_ENABLE_SSL_REVOCATION,
            )?;
            request.set(WINHTTP_OPTION_IGNORE_CERT_REVOCATION_OFFLINE, &1i32)?;
        }
        if let Some(Way::Http(name, port)) = &question.way {
            let name = match name.contains(':') && !name.starts_with('[') {
                true => format!("[{name}]"),
                false => name.clone(),
            };
            let mut proxy = wide(&format!("{name}:{port}"));
            request.set(
                WINHTTP_OPTION_PROXY,
                &WINHTTP_PROXY_INFO {
                    dwAccessType: WINHTTP_ACCESS_TYPE_NAMED_PROXY,
                    lpszProxy: proxy.as_mut_ptr(),
                    lpszProxyBypass: std::ptr::null_mut(),
                },
            )?;
        }
        let fields = format!(
            "User-Agent: {}\r\nAccept: */*\r\nRange: bytes={}\r\n",
            question.agent, question.range
        );
        let fields = wide(&fields);
        // SAFETY: the request is open, and the fields are as long as is said, without their zero.
        unsafe {
            let length = fields.len() as u32 - 1;
            done(WinHttpSendRequest(
                request.0,
                fields.as_ptr(),
                length,
                nothing.cast(),
                0,
                0,
                0,
            ))?;
            done(WinHttpReceiveResponse(request.0, std::ptr::null_mut()))?;
        }
        let head = head_of(&request)?;
        let status = head
            .split(' ')
            .nth(1)
            .and_then(|status| status.parse().ok());
        let left = head.lines().find_map(|line| {
            let (name, value) = line.split_once(':')?;
            let is_length = name.trim().eq_ignore_ascii_case("content-length");
            is_length.then(|| value.trim().parse().ok())?
        });
        Ok(Asks {
            request,
            _server: server,
            left,
            status: status.unwrap_or(0),
            head: head.into_bytes(),
            read: 0,
        })
    }

    /// The next bytes of the body. None are left at its end.
    fn body(&mut self, into: &mut [u8]) -> Result<usize, u32> {
        let (mut there, mut read) = (0, 0);
        // What is there is given at once: a read alone would wait until `into` is full.
        // SAFETY: the request is open, and `into` has room for as many bytes as are asked for.
        unsafe {
            done(WinHttpQueryDataAvailable(self.request.0, &mut there))?;
            let length = into.len().min(there as usize) as u32;
            if length > 0 {
                done(WinHttpReadData(
                    self.request.0,
                    into.as_mut_ptr().cast(),
                    length,
                    &mut read,
                ))?;
            }
        }
        match &mut self.left {
            // Windows says of a connection that ended early only that nothing more is there.
            Some(1..) if read == 0 => return Err(ERROR_WINHTTP_CONNECTION_ERROR),
            Some(left) => *left = left.saturating_sub(read.into()),
            None => {}
        }
        Ok(read as usize)
    }
}

/// The head of the answer as the server sent it, up to its empty line.
fn head_of(request: &Handle) -> Result<String, u32> {
    let mut bytes = 0;
    let query = |into: *mut u16, bytes: &mut u32| {
        // SAFETY: the request has an answer, and `into` as many bytes as is said, or is none to hear how many it takes.
        done(unsafe {
            WinHttpQueryHeaders(
                request.0,
                WINHTTP_QUERY_RAW_HEADERS_CRLF,
                std::ptr::null(),
                into.cast(),
                bytes,
                std::ptr::null_mut(),
            )
        })
    };
    // It says that this is too little.
    let _ = query(std::ptr::null_mut(), &mut bytes);
    let mut head = vec![0u16; (bytes as usize).div_ceil(2)];
    query(head.as_mut_ptr(), &mut bytes)?;
    head.truncate(bytes as usize / 2);
    let head = String::from_utf16_lossy(&head);
    Ok(format!(
        "{}\r\n\r\n",
        head.trim_end_matches(['\0', '\r', '\n'])
    ))
}

/// The answers of some questions, one after the other.
struct All {
    session: Arc<Handle>,
    now: Option<Asks>,
    left: VecDeque<Question>,
    stopped: Option<Stopped>,
}

impl All {
    /// Asks the next question, up to the head of its answer.
    fn next(&mut self) {
        self.now = None;
        let Some(question) = self.left.pop_front() else {
            return;
        };
        let begun = match Asks::begin(&self.session, &question) {
            // The server ended the connection meanwhile, as one does that heard nothing for a while. This is a new
            // one.
            Err(Why::Error(
                ERROR_WINHTTP_CONNECTION_ERROR
                | ERROR_WINHTTP_INVALID_SERVER_RESPONSE
                | ERROR_WINHTTP_RESEND_REQUEST,
            )) => Asks::begin(&self.session, &question),
            begun => begun,
        };
        match begun {
            Ok(asks) => self.now = Some(asks),
            Err(why) => self.stop(why, false),
        }
    }

    fn stop(&mut self, why: Why, has_begun: bool) {
        let (code, why) = match why {
            Why::Address => (NOT_STARTED, "it is no address to ask".to_owned()),
            Why::Error(error) => {
                let (code, said) = match error {
                    ERROR_WINHTTP_TIMEOUT => (TIMED_OUT, "the server took too long"),
                    ERROR_WINHTTP_NAME_NOT_RESOLVED => (NO_NAME, "nobody knows the server's name"),
                    ERROR_WINHTTP_CANNOT_CONNECT => (NOT_REACHED, "the server cannot be reached"),
                    ERROR_WINHTTP_CONNECTION_ERROR if has_begun => {
                        (CUT_OFF, "the answer was cut off")
                    }
                    ERROR_WINHTTP_CONNECTION_ERROR | ERROR_WINHTTP_INVALID_SERVER_RESPONSE => {
                        (LOST, "the connection ended")
                    }
                    ERROR_WINHTTP_SECURE_CHANNEL_ERROR => {
                        (NO_KEYS, "no secure connection was made")
                    }
                    ERROR_WINHTTP_SECURE_FAILURE => {
                        (NOT_TRUSTED, "the server's certificate is not trusted")
                    }
                    _ => (NOT_STARTED, "WinHTTP failed"),
                };
                (code, format!("{said} ({error})"))
            }
        };
        self.now = None;
        self.left.clear();
        self.stopped = Some(Stopped { why, code });
    }
}

impl Read for All {
    fn read(&mut self, into: &mut [u8]) -> io::Result<usize> {
        if into.is_empty() {
            return Ok(0);
        }
        // Why it ended early is for `end` to say, as `curl` does beside what it writes.
        while let Some(asks) = &mut self.now {
            let head = &asks.head[asks.read..];
            if !head.is_empty() {
                let length = head.len().min(into.len());
                into[..length].copy_from_slice(&head[..length]);
                asks.read += length;
                return Ok(length);
            }
            match asks.body(into) {
                Ok(0) => self.next(),
                Ok(length) => return Ok(length),
                Err(why) => self.stop(Why::Error(why), true),
            }
        }
        Ok(0)
    }
}

impl Answers for All {
    fn end(&mut self) -> Result<(), Stopped> {
        let mut rest = vec![0; 4096];
        while self.read(&mut rest).is_ok_and(|read| read > 0) {}
        self.stopped.clone().map_or(Ok(()), Err)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn x_fr36_an_address_is_taken_apart_and_one_with_a_password_is_none() {
        let own =
            |url| parts(url).map(|(https, name, port, path)| (https, name.to_owned(), port, path));
        assert_eq!(
            own("https://a.example/b?c#d"),
            Some((true, "a.example".into(), 443, "/b?c".into()))
        );
        assert_eq!(
            own("http://[::1]:80?x"),
            Some((false, "[::1]".into(), 80, "/?x".into()))
        );
        assert_eq!(
            own("http://[::1]"),
            Some((false, "[::1]".into(), 80, "/".into()))
        );
        for none in [
            "https://ana:secret@a/",
            "ftp://a/",
            "a",
            "https:///b",
            "https://a/\nb",
            "http://a:b/",
        ] {
            assert_eq!(own(none), None, "{none}");
        }
    }
}
