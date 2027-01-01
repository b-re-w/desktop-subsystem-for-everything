//! The service. One thread sees to all that happens, one waits for the host, and one for each agent. All of them sleep
//! while nothing does. Who logs on and off is told by the system's own notices.

use std::collections::HashMap;
use std::ffi::c_void;
use std::fs::File;
use std::io::{self, BufRead, BufReader};
use std::os::windows::io::{AsHandle, AsRawHandle, FromRawHandle, OwnedHandle};
use std::path::PathBuf;
use std::ptr::{null, null_mut};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use dsw_guest_link::{Host, Lender, Loan};
use dsw_guest_windows::falls::Falls;
use dsw_guest_windows::pipe::{hear, tell};
use dsw_guest_windows::queue::Queue;
use dsw_guest_windows::told::Told;
use dsx_base::background_process::{
    pipe, start_elsewhere, BackgroundChild, Console, Elsewhere, Start,
};
use dsx_base::user;
use dsx_guest_windows::types::envelope::Body;
use dsx_guest_windows::types::{GuestSays, LentBuffer};
use dsx_guest_windows::{decode, encode, guest_connect, local_hello, send_on};
use dsx_transport::{Closer, Connection, FrameSender};
use windows_sys::core::{w, PWSTR};
use windows_sys::Win32::Foundation::{
    DuplicateHandle, ERROR_CALL_NOT_IMPLEMENTED, ERROR_NO_TOKEN, HANDLE, NO_ERROR,
};
use windows_sys::Win32::System::EventLog::{
    DeregisterEventSource, RegisterEventSourceW, ReportEventW, EVENTLOG_WARNING_TYPE,
};
use windows_sys::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation,
    SetInformationJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
    JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
};
use windows_sys::Win32::System::Memory::{
    MapViewOfFile, UnmapViewOfFile, FILE_MAP_READ, MEMORY_MAPPED_VIEW_ADDRESS,
};
use windows_sys::Win32::System::RemoteDesktop::{
    WTSEnumerateSessionsW, WTSFreeMemory, WTSQueryUserToken, WTSSESSION_NOTIFICATION,
    WTS_SESSION_INFOW,
};
use windows_sys::Win32::System::Services::{
    RegisterServiceCtrlHandlerExW, SetServiceStatus, StartServiceCtrlDispatcherW,
    SERVICE_ACCEPT_SESSIONCHANGE, SERVICE_ACCEPT_SHUTDOWN, SERVICE_ACCEPT_STOP,
    SERVICE_CONTROL_INTERROGATE, SERVICE_CONTROL_SESSIONCHANGE, SERVICE_CONTROL_SHUTDOWN,
    SERVICE_CONTROL_STOP, SERVICE_RUNNING, SERVICE_STATUS, SERVICE_STATUS_HANDLE, SERVICE_STOPPED,
    SERVICE_TABLE_ENTRYW, SERVICE_WIN32_OWN_PROCESS,
};
use windows_sys::Win32::System::Threading::GetCurrentProcess;
use windows_sys::Win32::UI::WindowsAndMessaging::{WTS_SESSION_LOGOFF, WTS_SESSION_LOGON};

const NAME: *const u16 = w!("dswservice");
const AGENT: &str = "dswagent.exe";
/// What is started once beside the first agent, in a build for that alone.
const PROBE: Option<&str> = if cfg!(feature = "probe") {
    Some("dswprobe.exe")
} else {
    None
};
/// How long the host has for its answer to who this is.
const HELLO: Duration = Duration::from_secs(10);
/// The desktop that a user sees.
const DESKTOP: &str = r"winsta0\default";
/// Who may do what with an agent's process: the system all, and the user whose rights it has no more than wait for its
/// end. So no other program of that user's gets at the pipe in it.
const RIGHTS: &str = "D:P(A;;GA;;;SY)(A;;0x100000;;;OW)";

/// What happened.
enum Heard {
    /// The service is to end.
    Stop,
    /// Somebody logged on to the session, or off.
    Began(u32),
    Ended(u32),
    /// The agent of this number says something, or something that is no message.
    Said(u64, Result<Body, String>),
    /// It is gone, with what it ended with.
    Gone(u64, String),
    /// The host is gone that this number is of.
    HostGone(u64),
    /// The host says something of a window.
    Host(Body),
    /// The probe says a line.
    Probed(String),
}

/// What the system's notices are put into. There is one service in this process.
static HEARD: OnceLock<Arc<Queue<Heard>>> = OnceLock::new();

/// Writes down what went wrong, where whoever looks after the guest finds it.
fn log(what: &str) {
    let text: Vec<u16> = what.encode_utf16().chain([0]).collect();
    // SAFETY: texts that end with a zero, one of them, and no data.
    unsafe {
        let source = RegisterEventSourceW(null(), w!("DSW"));
        if !source.is_null() {
            let texts = [text.as_ptr()];
            ReportEventW(
                source,
                EVENTLOG_WARNING_TYPE,
                0,
                1,
                null_mut(),
                1,
                0,
                texts.as_ptr(),
                null(),
            );
            DeregisterEventSource(source);
        }
    }
}

/// Ends the agents with this process, however that ends.
struct Tie(OwnedHandle);

impl Tie {
    fn new() -> io::Result<Tie> {
        let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        // SAFETY: a job without a name, which is this one's own, and a structure of the kind and the size said.
        unsafe {
            let job = CreateJobObjectW(null(), null());
            if job.is_null() {
                return Err(io::Error::last_os_error());
            }
            let tie = Tie(OwnedHandle::from_raw_handle(job));
            let done = SetInformationJobObject(
                job,
                JobObjectExtendedLimitInformation,
                (&raw const limits).cast(),
                size_of_val(&limits) as u32,
            );
            match done {
                0 => Err(io::Error::last_os_error()),
                _ => Ok(tie),
            }
        }
    }

    fn holds(&self, child: &BackgroundChild) -> io::Result<()> {
        // SAFETY: a job and a process of this one's.
        match unsafe { AssignProcessToJobObject(self.0.as_raw_handle(), child.raw_handle()) } {
            0 => Err(io::Error::last_os_error()),
            _ => Ok(()),
        }
    }
}

struct Agent {
    number: u64,
    process: Arc<BackgroundChild>,
    /// Where it hears what the host says of its windows.
    into: File,
    begun: Instant,
    /// It said what cannot be, and nothing more of it is taken.
    is_over: bool,
}

/// The way to the host.
struct ToHost {
    number: u64,
    says: Box<dyn FrameSender>,
    lender: Lender,
    closer: Closer,
    begun: Instant,
}

struct Service {
    heard: Arc<Queue<Heard>>,
    tie: Tie,
    last: u64,
    host: ToHost,
    host_falls: Falls,
    told: Told,
    /// The sessions that somebody is logged on to, with how their agents fell.
    sessions: HashMap<u32, Falls>,
    agents: HashMap<u32, Agent>,
    /// What the agents lend, by the numbers that the host has for it.
    lent: HashMap<u32, Lent>,
    /// What is still to be started beside an agent.
    probe: Option<&'static str>,
}

/// Memory of an agent's that the host reads.
struct Lent {
    /// It goes before the view does, so that nobody reads what is not there.
    loan: Option<Loan>,
    at: MEMORY_MAPPED_VIEW_ADDRESS,
}

// SAFETY: the view is this process's, and is only given to the driver and taken away.
unsafe impl Send for Lent {}

impl Lent {
    /// The memory that `agent` names, as the host has it by `image`.
    fn new(
        agent: &BackgroundChild,
        told: &LentBuffer,
        image: u32,
        lender: &Lender,
    ) -> Result<Lent, String> {
        let failed = |what: &str| format!("{what}: {}", io::Error::last_os_error());
        let len = usize::try_from(told.length).map_err(|why| why.to_string())?;
        let mut section = null_mut();
        // SAFETY: an agent that is there, a number of its own that may be of nothing, and a place for the handle.
        let section = unsafe {
            let from = told.address as usize as HANDLE;
            let own = GetCurrentProcess();
            if DuplicateHandle(
                agent.raw_handle(),
                from,
                own,
                &mut section,
                FILE_MAP_READ,
                0,
                0,
            ) == 0
            {
                return Err(failed("taking the memory of a picture"));
            }
            OwnedHandle::from_raw_handle(section)
        };
        // SAFETY: what is no memory, or is shorter, is an error.
        let at = unsafe { MapViewOfFile(section.as_raw_handle(), FILE_MAP_READ, 0, 0, len) };
        if at.Value.is_null() {
            return Err(failed("looking into the memory of a picture"));
        }
        let mut lent = Lent { loan: None, at };
        // SAFETY: the view is there until the loan is gone.
        let loan = unsafe { lender.lend(at.Value.cast(), len, image) };
        lent.loan = Some(loan.map_err(|why| format!("lending the memory of a picture: {why}"))?);
        Ok(lent)
    }
}

impl Drop for Lent {
    fn drop(&mut self) {
        self.loan = None;
        // SAFETY: the view that was made for this one.
        unsafe { UnmapViewOfFile(self.at) };
    }
}

/// A program that was started, the pipe that what it writes comes out of, and the one that it reads.
type Started = (BackgroundChild, File, File);

/// Starts `name`, which lies beside this program, on the desktop of the user that `token` is of. The pipes end with it.
fn started(name: &str, token: &user::OwnedHandle) -> io::Result<Started> {
    let folder = std::env::current_exe()?;
    let folder: PathBuf = folder.parent().map(Into::into).unwrap_or_default();
    let program = folder.join(name);
    let (from, into) = pipe()?;
    let (hears, says) = pipe()?;
    let begins = Start {
        program: &program,
        line: name,
        folder: Some(&folder),
        env: &[],
        streams: [Some(hears.as_handle()), Some(into.as_handle()), None],
        console: Console::None,
        token: Some(token),
        under: None,
    };
    let elsewhere = Elsewhere {
        desktop: Some(DESKTOP),
        rights: Some(RIGHTS),
    };
    start_elsewhere(&begins, &elsewhere).map(|child| (child, from, says))
}

/// Begins to talk with the host, and has a thread wait until it is gone.
fn to_host(heard: &Arc<Queue<Heard>>, number: u64) -> Result<ToHost, String> {
    let mut host = Host::connect().map_err(|why| why.to_string())?;
    let own = local_hello(concat!("dswservice ", env!("CARGO_PKG_VERSION")), "");
    guest_connect(&mut host, &own, HELLO).map_err(|why| why.to_string())?;
    let closer = host.closer().map_err(|why| why.to_string())?;
    let says = host.try_clone_sender();
    let says = says.ok_or("the way to the host has one end only")?;
    let lender = host.lender();
    let heard = Arc::clone(heard);
    let waits = std::thread::Builder::new().name("host".to_owned());
    let waits = waits.spawn(move || {
        while let Ok(message) = host.recv(None) {
            if let Ok(body) = decode(&message) {
                heard.put(Heard::Host(body));
            }
        }
        heard.put(Heard::HostGone(number));
    });
    waits.map_err(|why| why.to_string())?;
    Ok(ToHost {
        number,
        says,
        lender,
        closer,
        begun: Instant::now(),
    })
}

/// The sessions there are already.
fn sessions() -> Vec<u32> {
    let mut list: *mut WTS_SESSION_INFOW = null_mut();
    let mut count = 0;
    // SAFETY: this very computer, and places for the list and its length. The list is given back once.
    unsafe {
        if WTSEnumerateSessionsW(null_mut(), 0, 1, &mut list, &mut count) == 0 {
            // It is too early for that, and whoever logs on is told of later.
            return Vec::new();
        }
        let all = std::slice::from_raw_parts(list, count as usize);
        let all = all.iter().map(|one| one.SessionId).collect();
        WTSFreeMemory(list.cast());
        all
    }
}

/// The rights of whoever is logged on to `session`. `None` when nobody is.
fn user_of(session: u32) -> io::Result<Option<user::OwnedHandle>> {
    let mut token = null_mut();
    // SAFETY: a place for the handle, which is this one's from then on.
    if unsafe { WTSQueryUserToken(session, &mut token) } != 0 {
        return Ok(Some(user::OwnedHandle(token)));
    }
    let why = io::Error::last_os_error();
    match why.raw_os_error() == Some(ERROR_NO_TOKEN as i32) {
        true => Ok(None),
        false => Err(why),
    }
}

impl Service {
    fn say(&mut self, news: Vec<Body>) {
        for body in news {
            if let Body::LentBufferGone(gone) = &body {
                self.lent.remove(&gone.image);
            }
            // The thread that waits for the host hears of its end as well, and then all is said anew.
            if send_on(&mut *self.host.says, body).is_err() {
                break;
            }
        }
    }

    /// Starts an agent in `session`, whose user it is.
    fn start(&mut self, session: u32, token: &user::OwnedHandle) -> io::Result<()> {
        let (process, mut from, into) = started(AGENT, token)?;
        let process = Arc::new(process);
        if let Err(why) = self.tie.holds(&process) {
            let _ = process.kill();
            return Err(why);
        }
        self.last += 1;
        let number = self.last;
        let (heard, child) = (Arc::clone(&self.heard), Arc::clone(&process));
        let waits = std::thread::Builder::new().name("agent".to_owned());
        let waits = waits.spawn(move || {
            loop {
                let said = match hear(&mut from) {
                    Ok(None) => break,
                    Ok(Some(message)) => decode(&message).map_err(|why| why.to_string()),
                    Err(why) => Err(why.to_string()),
                };
                let is_wrong = said.is_err();
                heard.put_later(Heard::Said(number, said));
                if is_wrong {
                    break;
                }
            }
            // One that says nothing more is of no use, if it is still there.
            let _ = child.kill();
            let ended = match child.wait_for(None) {
                Ok(code) => format!("it ended with {:#x}", code.unwrap_or(0)),
                Err(why) => why.to_string(),
            };
            heard.put(Heard::Gone(number, ended));
        });
        if let Err(why) = waits {
            let _ = process.kill();
            return Err(why);
        }
        let agent = Agent {
            number,
            process,
            into,
            begun: Instant::now(),
            is_over: false,
        };
        self.agents.insert(session, agent);
        if let Some(name) = self.probe.take() {
            if let Err(why) = self.start_probe(name, token) {
                let said = format!("{name} was not started: {why}");
                self.heard.put(Heard::Probed(said));
            }
        }
        Ok(())
    }

    /// Has a thread tell each line that the probe says, until it ended.
    fn start_probe(&self, name: &str, token: &user::OwnedHandle) -> io::Result<()> {
        let (child, from, _) = started(name, token)?;
        self.tie.holds(&child)?;
        let heard = Arc::clone(&self.heard);
        let waits = std::thread::Builder::new().name("probe".to_owned());
        waits.spawn(move || {
            for line in BufReader::new(from).lines().map_while(Result::ok) {
                heard.put_later(Heard::Probed(line));
            }
            let ended = child.wait_for(None).ok().flatten();
            let said = format!("the probe ended with {:#x}", ended.unwrap_or(u32::MAX));
            heard.put_later(Heard::Probed(said));
        })?;
        Ok(())
    }

    /// Has an agent in `session`, unless nobody is logged on there or one is there.
    fn has_agent(&mut self, session: u32) {
        while !self.agents.contains_key(&session) {
            let started = match user_of(session) {
                Ok(None) => return,
                Ok(Some(token)) => self.start(session, &token),
                Err(why) => Err(why),
            };
            let falls = self.sessions.entry(session).or_default();
            if let Err(why) = started {
                if !falls.may_begin_again(Duration::ZERO) {
                    log(&format!("Nobody tells the host of the windows in session {session}: the agent cannot be started: {why}"));
                    return;
                }
            }
        }
    }

    fn session_of(&self, number: u64) -> Option<u32> {
        let mut all = self.agents.iter();
        all.find(|(_, agent)| agent.number == number)
            .map(|(session, _)| *session)
    }

    fn said(&mut self, number: u64, said: Result<Body, String>) {
        let Some(session) = self.session_of(number) else {
            return;
        };
        if self.agents[&session].is_over {
            return;
        }
        let said = said.and_then(|body| {
            let lends = match &body {
                Body::LentBuffer(told) => Some(*told),
                _ => None,
            };
            let news = self.told.hear(session, body)?;
            if let (Some(told), [Body::LentBuffer(for_host)]) = (lends, &news[..]) {
                let agent = &self.agents[&session].process;
                let lent = Lent::new(agent, &told, for_host.image, &self.host.lender)?;
                self.lent.insert(for_host.image, lent);
            }
            Ok(news)
        });
        match said {
            Ok(news) => self.say(news),
            Err(why) => {
                log(&format!(
                    "The agent in session {session} is ended, since it said what cannot be: {why}"
                ));
                if let Some(agent) = self.agents.get_mut(&session) {
                    agent.is_over = true;
                    let _ = agent.process.kill();
                }
            }
        }
    }

    fn gone(&mut self, number: u64, how: &str) {
        let Some(session) = self.session_of(number) else {
            return;
        };
        let Some(agent) = self.agents.remove(&session) else {
            return;
        };
        let news = self.told.gone(session);
        self.say(news);
        let falls = self.sessions.entry(session).or_default();
        match falls.may_begin_again(agent.begun.elapsed()) {
            true => self.has_agent(session),
            false => log(&format!("Nobody tells the host of the windows in session {session} until somebody logs on again: the agent ended each time right after it began, and {how}")),
        }
    }

    /// Has the agent of the window hear what the host says of it.
    fn for_agent(&mut self, body: Body) {
        let Some((session, body)) = self.told.for_agent(body) else {
            return;
        };
        if let Some(agent) = self.agents.get_mut(&session) {
            // One that is gone is heard of by the end of its other pipe.
            let _ = tell(&mut agent.into, &encode(body));
        }
    }

    /// The host has ended the connection. Whether there is another one.
    fn host_gone(&mut self) -> bool {
        let mut lived = self.host.begun.elapsed();
        while self.host_falls.may_begin_again(lived) {
            self.last += 1;
            match to_host(&self.heard, self.last) {
                Ok(host) => {
                    self.host = host;
                    // It has none of the memory that the one before read. The agents lend anew when they are asked for all.
                    self.lent.clear();
                    let all = self.told.all();
                    self.say(all);
                    for asked in self.told.all_frames() {
                        self.for_agent(asked);
                    }
                    return true;
                }
                Err(why) => log(&format!("The host does not answer: {why}")),
            }
            lived = Duration::ZERO;
        }
        log("The host is told of no windows any more: it ended the connection each time right after it began");
        false
    }

    /// Sees to what happens until the service is to end.
    fn sees_to_it(&mut self) {
        let heard = Arc::clone(&self.heard);
        for session in sessions() {
            self.has_agent(session);
        }
        loop {
            match heard.take() {
                Heard::Stop => break,
                Heard::Began(session) => {
                    // Whoever logs on begins anew.
                    self.sessions.insert(session, Falls::default());
                    self.has_agent(session);
                }
                Heard::Ended(session) => {
                    self.sessions.remove(&session);
                    if let Some(agent) = self.agents.remove(&session) {
                        let _ = agent.process.kill();
                    }
                    let news = self.told.gone(session);
                    self.say(news);
                }
                Heard::Said(number, said) => self.said(number, said),
                Heard::Gone(number, how) => self.gone(number, &how),
                Heard::Probed(what) => self.say(vec![Body::GuestSays(GuestSays { what })]),
                Heard::HostGone(number) if number == self.host.number => {
                    if !self.host_gone() {
                        break;
                    }
                }
                Heard::HostGone(_) => {}
                Heard::Host(body) => self.for_agent(body),
            }
        }
        self.host.closer.close();
    }
}

fn service() -> Result<Service, String> {
    let heard = HEARD.get_or_init(Arc::default);
    let host = to_host(heard, 0)?;
    Ok(Service {
        heard: Arc::clone(heard),
        tie: Tie::new().map_err(|why| why.to_string())?,
        last: 0,
        host,
        host_falls: Falls::default(),
        told: Told::default(),
        sessions: HashMap::new(),
        agents: HashMap::new(),
        lent: HashMap::new(),
        probe: PROBE,
    })
}

unsafe extern "system" fn told(what: u32, event: u32, of: *mut c_void, _: *mut c_void) -> u32 {
    let heard = HEARD.get_or_init(Arc::default);
    match what {
        SERVICE_CONTROL_INTERROGATE => {}
        SERVICE_CONTROL_STOP | SERVICE_CONTROL_SHUTDOWN => heard.put(Heard::Stop),
        SERVICE_CONTROL_SESSIONCHANGE => {
            // SAFETY: with this one Windows gives such a structure, for as long as the call takes.
            let session = unsafe { (*of.cast::<WTSSESSION_NOTIFICATION>()).dwSessionId };
            // That one is locked changes nothing of its windows, and the host has no word for it.
            match event {
                WTS_SESSION_LOGON => heard.put(Heard::Began(session)),
                WTS_SESSION_LOGOFF => heard.put(Heard::Ended(session)),
                _ => {}
            }
        }
        _ => return ERROR_CALL_NOT_IMPLEMENTED,
    }
    NO_ERROR
}

fn is(status: SERVICE_STATUS_HANDLE, state: u32) {
    let takes = SERVICE_ACCEPT_STOP | SERVICE_ACCEPT_SHUTDOWN | SERVICE_ACCEPT_SESSIONCHANGE;
    let now = SERVICE_STATUS {
        dwServiceType: SERVICE_WIN32_OWN_PROCESS,
        dwCurrentState: state,
        dwControlsAccepted: if state == SERVICE_RUNNING { takes } else { 0 },
        ..Default::default()
    };
    // SAFETY: the handle that Windows gave for this service.
    unsafe { SetServiceStatus(status, &now) };
}

unsafe extern "system" fn begins(_: u32, _: *mut PWSTR) {
    // SAFETY: a name that ends with a zero, and a function of this program.
    let status = unsafe { RegisterServiceCtrlHandlerExW(NAME, Some(told), null()) };
    if status.is_null() {
        return;
    }
    // No start of the system waits for the host's answer.
    is(status, SERVICE_RUNNING);
    match service() {
        Ok(mut service) => service.sees_to_it(),
        // A host that has nobody for it is one that shows the guest's whole screen.
        Err(why) => log(&format!("The host is told of no windows: {why}")),
    }
    is(status, SERVICE_STOPPED);
}

pub fn run() {
    let all = [
        SERVICE_TABLE_ENTRYW {
            lpServiceName: NAME.cast_mut(),
            lpServiceProc: Some(begins),
        },
        SERVICE_TABLE_ENTRYW::default(),
    ];
    // SAFETY: the list ends with an empty one, and is there until the service ended.
    if unsafe { StartServiceCtrlDispatcherW(all.as_ptr()) } == 0 {
        // Only the system starts it as a service.
        std::process::exit(1);
    }
}
