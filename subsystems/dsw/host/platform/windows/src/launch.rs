//! Runs a program of an app in its container, and hears when it and all it started are gone.

use std::ffi::c_void;
use std::ptr::{null, null_mut};

use dsw_host_core::sandbox::Ended;
use dsw_view::files::Place;
use dsw_view::image::has_windows;
use dsw_view::paths::join;
use dsw_view::told::Told;
use dsx_base::user::OwnedHandle;
use windows_sys::Win32::Foundation::{
    DuplicateHandle, DUPLICATE_SAME_ACCESS, ERROR_FILE_NOT_FOUND, HANDLE, INVALID_HANDLE_VALUE,
};
use windows_sys::Win32::Security::{SECURITY_CAPABILITIES, TOKEN_DUPLICATE, TOKEN_QUERY};
use windows_sys::Win32::Storage::FileSystem::SYNCHRONIZE;
use windows_sys::Win32::System::Console::{
    GetStdHandle, STD_ERROR_HANDLE, STD_INPUT_HANDLE, STD_OUTPUT_HANDLE,
};
use windows_sys::Win32::System::Environment::{CreateEnvironmentBlock, DestroyEnvironmentBlock};
use windows_sys::Win32::System::JobObjects::{
    CreateJobObjectW, JobObjectAssociateCompletionPortInformation, JobObjectBasicProcessIdList,
    JobObjectExtendedLimitInformation, OpenJobObjectW, QueryInformationJobObject,
    SetInformationJobObject, TerminateJobObject, JOBOBJECT_ASSOCIATE_COMPLETION_PORT,
    JOBOBJECT_BASIC_PROCESS_ID_LIST, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
    JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
};
use windows_sys::Win32::System::Threading::{
    CreateProcessW, DeleteProcThreadAttributeList, GetCurrentProcess, GetExitCodeProcess,
    InitializeProcThreadAttributeList, OpenProcess, OpenProcessToken, RegisterWaitForSingleObject,
    ResumeThread, TerminateProcess, UnregisterWaitEx, UpdateProcThreadAttribute,
    WaitForSingleObject, CREATE_SUSPENDED, CREATE_UNICODE_ENVIRONMENT,
    EXTENDED_STARTUPINFO_PRESENT, INFINITE, LPPROC_THREAD_ATTRIBUTE_LIST, PROCESS_INFORMATION,
    PROC_THREAD_ATTRIBUTE_HANDLE_LIST, PROC_THREAD_ATTRIBUTE_JOB_LIST,
    PROC_THREAD_ATTRIBUTE_SECURITY_CAPABILITIES, STARTF_TITLEISAPPID, STARTF_USESTDHANDLES,
    STARTUPINFOEXW, WT_EXECUTEINWAITTHREAD, WT_EXECUTEONLYONCE,
};
use windows_sys::Win32::System::IO::{
    CreateIoCompletionPort, GetQueuedCompletionStatus, PostQueuedCompletionStatus,
};

use crate::container::{Capabilities, Container};
use crate::copies::Copies;
use crate::keys::Notes;
use crate::{failed, wide};

/// The right to end a job's processes and the one to ask which they are.
const JOB_TERMINATE_AND_QUERY: u32 = 0x8 | 0x4;
/// The message of a job whose last process is gone (`JOB_OBJECT_MSG_ACTIVE_PROCESS_ZERO`).
const NONE_LEFT: u32 = 4;
/// Those of one whose process ended, by itself or broken (`JOB_OBJECT_MSG_EXIT_PROCESS`,
/// `JOB_OBJECT_MSG_ABNORMAL_EXIT_PROCESS`).
const ONE_LESS: [u32; 2] = [7, 8];
/// Who a message at the port is from.
const OF_JOB: usize = 1;
const OF_NOTES: usize = 2;
const OF_FIRST: usize = 3;

/// The processes of an app, or of one run of it. They end with the last handle, so with this program.
pub struct Job(OwnedHandle);

impl Job {
    pub fn new(name: Option<&str>) -> Result<Job, String> {
        let name = name.map(wide);
        // SAFETY: the name is null or ends with a zero.
        let job =
            unsafe { CreateJobObjectW(null(), name.as_ref().map_or(null(), |name| name.as_ptr())) };
        if job.is_null() {
            return Err(failed("making the app's job"));
        }
        let job = Job(OwnedHandle(job));
        let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        job.set(JobObjectExtendedLimitInformation, &limits)?;
        Ok(job)
    }

    fn set<T>(&self, class: i32, information: &T) -> Result<(), String> {
        // SAFETY: the structure outlives the call and is as long as said.
        let done = unsafe {
            SetInformationJobObject(
                self.0 .0,
                class,
                (information as *const T).cast(),
                size_of::<T>() as u32,
            )
        };
        if done == 0 {
            return Err(failed("setting up the app's job"));
        }
        Ok(())
    }

    pub fn handle(&self) -> HANDLE {
        self.0 .0
    }

    /// Ends every process of the job `name`, and returns once they are gone. No such job means
    /// that none runs.
    pub fn end(name: &str) -> Result<(), String> {
        let letters = wide(name);
        // SAFETY: the name ends with a zero.
        let job = unsafe { OpenJobObjectW(JOB_TERMINATE_AND_QUERY, 0, letters.as_ptr()) };
        if job.is_null() {
            let why = std::io::Error::last_os_error();
            return match why.raw_os_error() {
                Some(code) if code == ERROR_FILE_NOT_FOUND as i32 => Ok(()),
                _ => Err(format!("finding the app's programs: {why}")),
            };
        }
        let job = Job(OwnedHandle(job));
        loop {
            let running = job.running()?;
            if running.is_empty() {
                return Ok(());
            }
            // SAFETY: the job is open, and so are the processes.
            unsafe {
                if TerminateJobObject(job.handle(), 1) == 0 {
                    return Err(failed("ending the app's programs"));
                }
                for process in running {
                    WaitForSingleObject(process.0, INFINITE);
                }
            }
        }
    }

    fn running(&self) -> Result<Vec<OwnedHandle>, String> {
        let head = std::mem::offset_of!(JOBOBJECT_BASIC_PROCESS_ID_LIST, ProcessIdList);
        let mut count = 64;
        loop {
            let mut room = vec![0usize; head / size_of::<usize>() + count];
            // SAFETY: the room is as long as said and aligned for the structure.
            let done = unsafe {
                QueryInformationJobObject(
                    self.handle(),
                    JobObjectBasicProcessIdList,
                    room.as_mut_ptr().cast(),
                    size_of_val(room.as_slice()) as u32,
                    null_mut(),
                )
            };
            // SAFETY: the structure begins with these two numbers, whatever the answer was.
            let list = unsafe { &*room.as_ptr().cast::<JOBOBJECT_BASIC_PROCESS_ID_LIST>() };
            let (all, listed) = (
                list.NumberOfAssignedProcesses as usize,
                list.NumberOfProcessIdsInList as usize,
            );
            if all > count {
                count = all * 2;
                continue;
            }
            if done == 0 {
                return Err(failed("listing the app's programs"));
            }
            let ids = &room[head / size_of::<usize>()..][..listed];
            return Ok(ids
                .iter()
                // SAFETY: the call checks the number. One that is gone needs no waiting.
                .map(|id| unsafe { OpenProcess(SYNCHRONIZE, 0, *id as u32) })
                .filter(|process| !process.is_null())
                .map(OwnedHandle)
                .collect());
        }
    }
}

/// What a program is run with.
pub struct Launch<'a> {
    pub container: &'a Container,
    pub capabilities: &'a Capabilities,
    /// All the app's processes, whichever run they are of.
    pub app: &'a Job,
    pub told: &'a Told,
    /// The program, its arguments and the folder it starts in, as the app sees them.
    pub path: &'a str,
    pub arguments: &'a str,
    pub folder: &'a str,
    pub notes: &'a Notes,
    /// Where programs of the folders the user opened are started from, when any is open.
    pub copies: Option<&'a Copies>,
}

/// Where the kernel finds what the app calls `path`.
fn actual(
    told: &Told,
    path: &str,
    offered: impl FnOnce(&Copies) -> Result<String, String>,
    copies: Option<&Copies>,
) -> Result<String, String> {
    Ok(match (told.file(path, false), copies) {
        (Place::Own(own), _) => own,
        (Place::System(own), _) if std::path::Path::new(&own).exists() => own,
        (Place::Offered, Some(copies)) => offered(copies)?,
        _ => path.to_owned(),
    })
}

/// Whether the program at `path` is one of windows. What a terminal shows of another would be its
/// identifier.
fn is_of_windows(path: &str) -> bool {
    std::fs::File::open(path).is_ok_and(|mut file| has_windows(&mut file).unwrap_or(false))
}

/// The variables a program of this user starts with, and not those this one has, which its
/// terminal may have changed. An installer that asks for an administrator's rights starts without
/// them: it needs none for the app's own files and keys.
fn variables() -> Result<Vec<u16>, String> {
    let mut token = null_mut();
    let mut block = null_mut();
    // SAFETY: this process's own token; the block is a list of texts that each end with a zero,
    // with an empty one at the end, and is given back below.
    let mut all = unsafe {
        if OpenProcessToken(
            GetCurrentProcess(),
            TOKEN_QUERY | TOKEN_DUPLICATE,
            &mut token,
        ) == 0
        {
            return Err(failed("opening this user's token"));
        }
        let token = OwnedHandle(token);
        if CreateEnvironmentBlock(&mut block, token.0, 0) == 0 {
            return Err(failed("reading the user's variables"));
        }
        let (mut at, mut all) = (block.cast::<u16>().cast_const(), Vec::new());
        while *at != 0 {
            let length = (0..).take_while(|end| *at.add(*end) != 0).count();
            all.push(String::from_utf16_lossy(std::slice::from_raw_parts(
                at, length,
            )));
            at = at.add(length + 1);
        }
        DestroyEnvironmentBlock(block);
        all
    };
    all.push("__COMPAT_LAYER=RunAsInvoker".to_owned());
    // The host looks for a variable in a sorted list.
    all.sort_by_key(|variable| {
        let name = variable[1.min(variable.len())..]
            .find('=')
            .map_or(variable.len(), |at| at + 1);
        variable[..name].to_uppercase()
    });
    let mut block: Vec<u16> = all.iter().flat_map(|variable| wide(variable)).collect();
    block.push(0);
    Ok(block)
}

/// Attributes of a new process that are more than flags.
struct Attributes {
    list: Vec<usize>,
}

impl Attributes {
    fn new(count: u32) -> Result<Attributes, String> {
        let mut size = 0;
        // SAFETY: with no list the call only says how large one is; the second has that room.
        unsafe {
            InitializeProcThreadAttributeList(null_mut(), count, 0, &mut size);
            let mut list = vec![0usize; size.div_ceil(size_of::<usize>())];
            if InitializeProcThreadAttributeList(list.as_mut_ptr().cast(), count, 0, &mut size) == 0
            {
                return Err(failed("preparing the app's container"));
            }
            Ok(Attributes { list })
        }
    }

    fn pointer(&mut self) -> LPPROC_THREAD_ATTRIBUTE_LIST {
        self.list.as_mut_ptr().cast()
    }

    /// # Safety
    ///
    /// `value` outlives this list.
    unsafe fn set<T>(&mut self, attribute: u32, value: &[T]) -> Result<(), String> {
        let list = self.pointer();
        // SAFETY: the list was made for as many attributes as are set.
        let done = unsafe {
            UpdateProcThreadAttribute(
                list,
                0,
                attribute as usize,
                value.as_ptr().cast(),
                size_of_val(value),
                null_mut(),
                null(),
            )
        };
        if done == 0 {
            return Err(failed("preparing the app's container"));
        }
        Ok(())
    }
}

impl Drop for Attributes {
    fn drop(&mut self) {
        // SAFETY: the list was made in `new`.
        unsafe { DeleteProcThreadAttributeList(self.pointer()) };
    }
}

/// A copy of one of this program's input and outputs that a new process may have.
fn stream(which: u32) -> Option<OwnedHandle> {
    let mut copy = null_mut();
    // SAFETY: the handle is this process's, and the kernel checks it.
    unsafe {
        let own = GetStdHandle(which);
        let this = GetCurrentProcess();
        let is_one = !own.is_null() && own != INVALID_HANDLE_VALUE;
        (is_one && DuplicateHandle(this, own, this, &mut copy, 0, 1, DUPLICATE_SAME_ACCESS) != 0)
            .then_some(OwnedHandle(copy))
    }
}

/// Has an event, or the end of a process, wake whoever waits at a port, as one `FROM` it.
struct Waking<const FROM: usize>(HANDLE);

impl<const FROM: usize> Waking<FROM> {
    /// # Safety
    ///
    /// `event` and `port` stay open for as long as this.
    unsafe fn new(event: HANDLE, port: &OwnedHandle, how: u32) -> Result<Self, String> {
        unsafe extern "system" fn wake<const FROM: usize>(port: *mut c_void, _: bool) {
            // SAFETY: the port outlives the wait.
            unsafe { PostQueuedCompletionStatus(port, 0, FROM, null()) };
        }
        let mut wait = null_mut();
        // SAFETY: the caller's promise; the wait ends when this is dropped.
        let waits = unsafe {
            RegisterWaitForSingleObject(&mut wait, event, Some(wake::<FROM>), port.0, INFINITE, how)
        };
        if waits == 0 {
            return Err(failed("listening to the app"));
        }
        Ok(Waking(wait))
    }
}

impl<const FROM: usize> Drop for Waking<FROM> {
    fn drop(&mut self) {
        // SAFETY: the wait is this value's own. The call returns once nothing of it runs.
        unsafe { UnregisterWaitEx(self.0, INVALID_HANDLE_VALUE) };
    }
}

impl Launch<'_> {
    /// Runs the program until it and all it started are gone. One that tries to install a driver is
    /// ended at once. `goes_on` is asked as the sandbox's platform is to ask it.
    pub fn run(&self, goes_on: &mut dyn FnMut(&Ended) -> bool) -> Result<Ended, String> {
        let job = Job::new(None)?;
        // SAFETY: a port of this process alone.
        let port = unsafe { CreateIoCompletionPort(INVALID_HANDLE_VALUE, null_mut(), 0, 1) };
        if port.is_null() {
            return Err(failed("making the port the app's end is heard at"));
        }
        let port = OwnedHandle(port);
        job.set(
            JobObjectAssociateCompletionPortInformation,
            &JOBOBJECT_ASSOCIATE_COMPLETION_PORT {
                CompletionKey: OF_JOB as *mut c_void,
                CompletionPort: port.0,
            },
        )?;
        // SAFETY: the notes and the port outlive the wait.
        let _notes =
            unsafe { Waking::<OF_NOTES>::new(self.notes.event(), &port, WT_EXECUTEINWAITTHREAD) }?;
        self.notes.listen()?;
        let process = self.start(&job)?;
        // SAFETY: the process and the port outlive the wait.
        let _first = unsafe {
            Waking::<OF_FIRST>::new(
                process.0,
                &port,
                WT_EXECUTEINWAITTHREAD | WT_EXECUTEONLYONCE,
            )
        }?;
        let ended = || {
            let mut code = 0;
            // SAFETY: the process's handle is open.
            if unsafe { GetExitCodeProcess(process.0, &mut code) } == 0 {
                return Err(failed("reading what the app ended with"));
            }
            Ok(Ended {
                code,
                driver: self.notes.has("driver"),
                service: self.notes.has("service"),
            })
        };
        // Whether the first program ended, and whether anybody still wants to know of the others.
        let (mut has_ended, mut asks) = (false, true);
        loop {
            let (mut message, mut from, mut about) = (0, 0, null_mut());
            // SAFETY: out pointers that outlive the call.
            let heard = unsafe {
                GetQueuedCompletionStatus(port.0, &mut message, &mut from, &mut about, INFINITE)
            };
            if heard == 0 {
                return Err(failed("waiting for the app"));
            }
            if from == OF_JOB && message == NONE_LEFT {
                break;
            }
            if from == OF_NOTES {
                self.notes.listen()?;
                if self.notes.has("driver") {
                    // SAFETY: the job is open.
                    unsafe { TerminateJobObject(job.handle(), 1) };
                }
            }
            has_ended |= from == OF_FIRST;
            let is_news = from == OF_FIRST || from == OF_JOB && ONE_LESS.contains(&message);
            if has_ended && asks && is_news {
                asks = !goes_on(&ended()?);
            }
        }
        ended()
    }

    fn start(&self, job: &Job) -> Result<OwnedHandle, String> {
        let copy = |copies: &Copies| copies.of_program(self.path);
        let program = actual(self.told, self.path, copy, self.copies)?;
        let folder = match self.folder {
            "" => self.path.rsplit_once('\\').map_or("", |(folder, _)| folder),
            folder => folder,
        };
        let folder = join(folder, "");
        let copy = |copies: &Copies| copies.of_folder(&folder);
        let folder = wide(&actual(self.told, &folder, copy, self.copies)?);
        let mut line = wide(format!("\"{}\" {}", self.path, self.arguments).trim_end());
        let variables = variables()?;

        let mut capabilities = self.capabilities.list();
        let container = [SECURITY_CAPABILITIES {
            AppContainerSid: self.container.sid(),
            Capabilities: if capabilities.is_empty() {
                null_mut()
            } else {
                capabilities.as_mut_ptr()
            },
            CapabilityCount: capabilities.len() as u32,
            Reserved: 0,
        }];
        // The app's own first: the job of this run is within it.
        let jobs = [self.app.handle(), job.handle()];
        let streams = [STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, STD_ERROR_HANDLE].map(stream);
        let handle = |at: usize| streams[at].as_ref().map_or(null_mut(), |stream| stream.0);
        let handed: Vec<HANDLE> = streams.iter().flatten().map(|stream| stream.0).collect();
        let mut attributes = Attributes::new(3)?;
        // SAFETY: all three outlive the list.
        unsafe {
            attributes.set(PROC_THREAD_ATTRIBUTE_SECURITY_CAPABILITIES, &container)?;
            attributes.set(PROC_THREAD_ATTRIBUTE_JOB_LIST, &jobs)?;
            // An empty list is refused.
            if !handed.is_empty() {
                attributes.set(PROC_THREAD_ATTRIBUTE_HANDLE_LIST, &handed)?;
            }
        }
        let mut start = STARTUPINFOEXW::default();
        start.StartupInfo.cb = size_of::<STARTUPINFOEXW>() as u32;
        if !handed.is_empty() {
            start.StartupInfo.dwFlags |= STARTF_USESTDHANDLES;
            start.StartupInfo.hStdInput = handle(0);
            start.StartupInfo.hStdOutput = handle(1);
            start.StartupInfo.hStdError = handle(2);
        }
        // The taskbar takes the program's windows for those of its entry in the start menu.
        let mut window_id = wide(&self.told.window_id);
        if is_of_windows(&program) {
            start.StartupInfo.dwFlags |= STARTF_TITLEISAPPID;
            start.StartupInfo.lpTitle = window_id.as_mut_ptr();
        }
        start.lpAttributeList = attributes.pointer();
        let mut made = PROCESS_INFORMATION::default();
        // SAFETY: every text ends with a zero, the line may be written to, the start information
        // is the long one the flag announces, and only the handles of its list are inherited.
        let started = unsafe {
            CreateProcessW(
                wide(&program).as_ptr(),
                line.as_mut_ptr(),
                null(),
                null(),
                i32::from(!handed.is_empty()),
                EXTENDED_STARTUPINFO_PRESENT | CREATE_SUSPENDED | CREATE_UNICODE_ENVIRONMENT,
                variables.as_ptr().cast(),
                folder.as_ptr(),
                &start.StartupInfo,
                &mut made,
            )
        };
        if started == 0 {
            return Err(failed(&format!("starting {}", self.path)));
        }
        let (process, thread) = (OwnedHandle(made.hProcess), OwnedHandle(made.hThread));
        let library: Vec<u8> = self.told.library.bytes().chain([0]).collect();
        // SAFETY: the process has not run yet, and both handles are open.
        unsafe {
            // Without the library the app would look for its files on the host and be refused.
            let told = self.told.text();
            if !dsw_detours::put_in(&made, &library, told.as_bytes(), CreateProcessW)
                || ResumeThread(thread.0) == u32::MAX
            {
                let why = failed(&format!("preparing {}", self.path));
                TerminateProcess(process.0, 1);
                return Err(why);
            }
        }
        Ok(process)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn w_fr11_an_installer_starts_with_the_users_variables_and_no_question() {
        let block = variables().unwrap();
        assert!(block.ends_with(&[0, 0]));
        let text = String::from_utf16_lossy(&block).to_uppercase();
        let all: Vec<&str> = text.split('\0').filter(|line| !line.is_empty()).collect();
        assert!(all.contains(&"__COMPAT_LAYER=RUNASINVOKER"));
        assert!(all.iter().any(|line| line.starts_with("USERPROFILE=")));
    }

    /// Starts a program of the system's that never runs, with some of what an app is started with.
    fn starts(
        container: Option<&[SECURITY_CAPABILITIES]>,
        jobs: &[HANDLE],
        streams: &[HANDLE],
        variables: Option<&[u16]>,
        folder: Option<&str>,
    ) -> Result<(), String> {
        let system = std::env::var("SystemRoot").unwrap();
        let program = wide(&format!(r"{system}\System32\cmd.exe"));
        let folder = folder.map(wide);
        let mut attributes = Attributes::new(3)?;
        let mut start = STARTUPINFOEXW::default();
        start.StartupInfo.cb = size_of::<STARTUPINFOEXW>() as u32;
        let mut made = PROCESS_INFORMATION::default();
        // SAFETY: as in `Launch::start`; the process is ended before it runs.
        unsafe {
            if let Some(container) = container {
                attributes.set(PROC_THREAD_ATTRIBUTE_SECURITY_CAPABILITIES, container)?;
            }
            if !jobs.is_empty() {
                attributes.set(PROC_THREAD_ATTRIBUTE_JOB_LIST, jobs)?;
            }
            if let [input, output, mistakes] = *streams {
                attributes.set(PROC_THREAD_ATTRIBUTE_HANDLE_LIST, streams)?;
                start.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
                start.StartupInfo.hStdInput = input;
                start.StartupInfo.hStdOutput = output;
                start.StartupInfo.hStdError = mistakes;
            }
            start.lpAttributeList = attributes.pointer();
            let started = CreateProcessW(
                program.as_ptr(),
                null_mut(),
                null(),
                null(),
                i32::from(!streams.is_empty()),
                EXTENDED_STARTUPINFO_PRESENT | CREATE_SUSPENDED | CREATE_UNICODE_ENVIRONMENT,
                variables.map_or(null(), |all| all.as_ptr().cast()),
                folder.as_ref().map_or(null(), |folder| folder.as_ptr()),
                &start.StartupInfo,
                &mut made,
            );
            if started == 0 {
                return Err(std::io::Error::last_os_error().to_string());
            }
            let (process, _thread) = (OwnedHandle(made.hProcess), OwnedHandle(made.hThread));
            TerminateProcess(process.0, 0);
        }
        Ok(())
    }

    /// Each part is tried alone and then with the others, so that a host that refuses one says which.
    #[test]
    fn w_fr11_the_host_takes_every_part_of_an_apps_start() {
        let name = format!("DSW-Test-{}.start", std::process::id());
        let container = Container::make(&name).unwrap();
        let inside = [SECURITY_CAPABILITIES {
            AppContainerSid: container.sid(),
            Capabilities: null_mut(),
            CapabilityCount: 0,
            Reserved: 0,
        }];
        let (app, run) = (Job::new(Some(&name)).unwrap(), Job::new(None).unwrap());
        let jobs = [app.handle(), run.handle()];
        let kept = [STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, STD_ERROR_HANDLE].map(stream);
        let streams: Vec<HANDLE> = kept.iter().flatten().map(|stream| stream.0).collect();
        // A test may be run without one of the three.
        let streams = if streams.len() == 3 {
            &streams[..]
        } else {
            &[]
        };
        let own = variables().unwrap();
        let folder = container.folder().unwrap();
        let folder = folder.to_str();
        let tries = [
            ("nothing", starts(None, &[], &[], None, None)),
            ("the variables", starts(None, &[], &[], Some(&own), None)),
            ("the folder", starts(None, &[], &[], None, folder)),
            ("the streams", starts(None, &[], streams, None, None)),
            ("one job", starts(None, &jobs[..1], &[], None, None)),
            ("both jobs", starts(None, &jobs, &[], None, None)),
            ("the container", starts(Some(&inside), &[], &[], None, None)),
            (
                "the container and one job",
                starts(Some(&inside), &jobs[..1], &[], None, None),
            ),
            (
                "the container and both jobs",
                starts(Some(&inside), &jobs, &[], None, None),
            ),
            (
                "the container and the variables",
                starts(Some(&inside), &[], &[], Some(&own), None),
            ),
            (
                "the container and the streams",
                starts(Some(&inside), &[], streams, None, None),
            ),
            (
                "everything",
                starts(Some(&inside), &jobs, streams, Some(&own), folder),
            ),
        ];
        container.remove().unwrap();
        let refused: Vec<_> = tries.iter().filter(|(_, done)| done.is_err()).collect();
        assert!(refused.is_empty(), "{refused:#?}");
    }
}
