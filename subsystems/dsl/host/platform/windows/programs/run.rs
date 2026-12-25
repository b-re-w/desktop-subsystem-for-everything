//! Runs one program of Windows for a program of the guest, from its start to its exit code.
//!
//! A stream that is a terminal in the guest is a console here, and any other a pipe: a program
//! asks which of them it has, and writes otherwise to each. A program that is made for a console
//! always gets one, since it would open a window for one of its own, and one that is made for
//! windows gets none.
//!
//! All that the program wrote reaches the guest before its exit code does.

use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::os::windows::io::{AsHandle, AsRawHandle, BorrowedHandle, FromRawHandle, OwnedHandle};
use std::path::Path;
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{sync_channel, Receiver, SyncSender, TrySendError};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::{Scope, ScopedJoinHandle};

use dsl_run_protocol::types::{Exited, Output, Refused, RunProgram, Started, Stream, WantInput};
use dsl_run_protocol::{decode, encode, Body, NOT_RUN, PIECE};
use dsx_base::background_process::{pipe, start, BackgroundChild, Console, Start};
use dsx_base::user::ordinary_token;
use dsx_base::user_folders::{own_folder, UserFolder};
use dsx_process::pseudo_console::{asks_for_the_cursor, Answers, PseudoConsole};
use dsx_transport::{Connection, FrameSender};
use windows_sys::Win32::Foundation::{
    ERROR_ELEVATION_REQUIRED, ERROR_FILE_NOT_FOUND, ERROR_PATH_NOT_FOUND, WAIT_FAILED,
    WAIT_OBJECT_0,
};
use windows_sys::Win32::System::Pipes::PeekNamedPipe;
use windows_sys::Win32::System::Threading::{
    CreateEventW, SetEvent, WaitForMultipleObjects, INFINITE,
};

use crate::programs::{guest_code, Line};

/// The exit code of a program that is not there, as shells have it.
const NOT_FOUND: i32 = 127;

/// The guest, which several threads tell something.
struct Guest(Mutex<Box<dyn FrameSender>>);

impl Guest {
    /// Whether it still takes anything.
    fn tell(&self, body: Body) -> bool {
        let mut sender = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        sender.send(&encode(body)).is_ok()
    }

    fn output(&self, stream: Stream, data: Vec<u8>) -> bool {
        let stream = stream.into();
        self.tell(Body::Output(Output { stream, data }))
    }
}

/// Says once that the guest's program is gone, to a thread that waits for the program's end too.
struct Gone(OwnedHandle);

impl Gone {
    fn new() -> io::Result<Gone> {
        // SAFETY: an event without a name, that stays set once it is.
        let event = unsafe { CreateEventW(null(), 1, 0, null()) };
        if event.is_null() {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: just made, and nobody else's.
        Ok(Gone(unsafe { OwnedHandle::from_raw_handle(event) }))
    }

    fn say(&self) {
        // SAFETY: an event that is open.
        unsafe { SetEvent(self.0.as_raw_handle()) };
    }

    /// Sleeps until `child` ended, whose exit code it gives, or the guest's program is gone.
    fn or_end_of(&self, child: &BackgroundChild) -> io::Result<Option<u32>> {
        let both = [child.raw_handle(), self.0.as_raw_handle()];
        // SAFETY: two open handles, which live through the call.
        match unsafe { WaitForMultipleObjects(2, both.as_ptr(), 0, INFINITE) } {
            // The first of the two that is so, when both are.
            WAIT_OBJECT_0 => child.try_wait(),
            WAIT_FAILED => Err(io::Error::last_os_error()),
            _ => Ok(None),
        }
    }
}

/// Runs what `asked` says, which `line` is read from, and tells the guest on `connection`.
pub fn run(mut connection: Box<dyn Connection>, asked: &RunProgram, line: Line) {
    let refuse = |connection: &mut dyn Connection, why: &dyn std::fmt::Display| {
        let (why, code) = (why.to_string(), NOT_RUN);
        let _ = connection.send(&encode(Body::Refused(Refused { why, code })));
    };
    let closer = connection.closer();
    let (Some(sender), Ok(closer)) = (connection.try_clone_sender(), closer) else {
        return refuse(&mut *connection, &"the connection does not go both ways");
    };
    let console = is_for_a_console(Path::new(&line.program));
    let seen = asked.input_is_console || asked.output_is_console || asked.error_is_console;
    let size = asked.size.unwrap_or_default();
    let opened = console
        .then(|| PseudoConsole::open(size.rows, size.cols, seen))
        .transpose();
    let made = opened.and_then(|console| Ok((console, Pipes::make(asked)?, Gone::new()?)));
    let (console, pipes, gone) = match made {
        Ok(made) => made,
        Err(why) => return refuse(&mut *connection, &why),
    };
    let guest = Arc::new(Guest(Mutex::new(sender)));
    let (console, screen) = match console {
        Some((console, screen)) => (Some(console), Some(screen)),
        None => (None, None),
    };
    // Before the first byte of the console's, which begins with a question to the terminal.
    let uses_console = console.is_some() && seen;
    guest.tell(Body::Started(Started { uses_console }));

    let ended = AtomicBool::new(false);
    let (typed, types) = sync_channel(1);
    std::thread::scope(|threads| {
        let (guest, console, gone, ended) = (&guest, console.as_ref(), &gone, &ended);
        let answers = asked.answers && seen;
        // Before the program: its start waits until the console was answered.
        let shown = screen.zip(console).map(|(screen, console)| {
            threads.spawn(move || show(guest, console, screen, seen, answers))
        });
        threads.spawn(move || {
            listen(&mut *connection, console, &typed);
            gone.say();
        });

        let done = start_it(asked, &line, console, &pipes, guest);
        let outcome = match done {
            Ok(child) => {
                let reading = pipes.serve(threads, guest, ended, types);
                let end = gone.or_end_of(&child);
                // What the program left in the pipes goes to the guest first.
                ended.store(true, Ordering::Release);
                reading.finish();
                end.map_err(|why| (why.to_string(), NOT_RUN))
            }
            Err(failed) => Err(failed),
        };
        // This ends what else runs in the console, and is what a terminal's end is when the
        // guest's program is gone. The rest of what it shows comes with it.
        if let Some(console) = console {
            console.close();
        }
        if let Some(shown) = shown {
            let _ = shown.join();
        }
        match outcome {
            Ok(Some(code)) => {
                let code = guest_code(code);
                guest.tell(Body::Exited(Exited { code }));
            }
            // Nobody is there to tell.
            Ok(None) => {}
            Err((why, code)) => {
                guest.tell(Body::Refused(Refused { why, code }));
            }
        }
        // It has all of it, so the thread that listens to it ends.
        closer.close();
    });
}

fn start_it(
    asked: &RunProgram,
    line: &Line,
    console: Option<&PseudoConsole>,
    pipes: &Pipes,
    guest: &Guest,
) -> Result<BackgroundChild, (String, i32)> {
    let failed = |why: io::Error| {
        let code = |code: u32| why.raw_os_error() == Some(code as i32);
        if code(ERROR_ELEVATION_REQUIRED) {
            let why = "it asks for an administrator's rights, which a distribution has none of; \
                       start it from Windows";
            (why.to_owned(), NOT_RUN)
        } else if code(ERROR_FILE_NOT_FOUND) || code(ERROR_PATH_NOT_FOUND) {
            (why.to_string(), NOT_FOUND)
        } else {
            (why.to_string(), NOT_RUN)
        }
    };
    let token = ordinary_token().map_err(failed)?;
    let there = line.folder.clone().and_then(|folder| {
        let there = Path::new(&folder).is_dir();
        there
            .then_some(folder)
            .ok_or_else(|| "it is no folder of Windows".to_owned())
    });
    let folder = match there {
        Ok(folder) => folder.into(),
        Err(why) => {
            let home = own_folder(UserFolder::Profile).map_err(|why| (why, NOT_RUN))?;
            let said = format!("dsl: {} starts in {}: {why}\n", asked.name, home.display());
            guest.output(Stream::Error, said.into_bytes());
            home
        }
    };
    let start_as = Start {
        program: Path::new(&line.program),
        line: &line.line,
        folder: Some(&folder),
        env: &line.variables,
        streams: pipes.childs(),
        console: Console::None,
        token: token.as_ref(),
    };
    match console {
        Some(console) => console.start(&start_as),
        None => start(&start_as),
    }
    .map_err(failed)
}

/// The pipes of a program: the end that reads and the end that writes of each.
struct Pipes {
    input: Option<(File, File)>,
    output: Option<(File, File)>,
    error: Option<(File, File)>,
    error_with_output: bool,
}

impl Pipes {
    fn make(asked: &RunProgram) -> io::Result<Pipes> {
        let one = |is_console: bool| (!is_console).then(pipe).transpose();
        let error_with_output =
            asked.error_with_output && !asked.output_is_console && !asked.error_is_console;
        Ok(Pipes {
            input: one(asked.input_is_console)?,
            output: one(asked.output_is_console)?,
            error: one(asked.error_is_console || error_with_output)?,
            error_with_output,
        })
    }

    /// The program's end of each. A stream without one is the console's.
    fn childs(&self) -> [Option<BorrowedHandle<'_>>; 3] {
        let input = self.input.as_ref().map(|(reads, _)| reads.as_handle());
        let output = self.output.as_ref().map(|(_, writes)| writes.as_handle());
        let error = self.error.as_ref().map(|(_, writes)| writes.as_handle());
        let error = if self.error_with_output {
            output
        } else {
            error
        };
        [input, output, error]
    }

    /// Carries the bytes of a program that was started, until [`Reading::finish`].
    fn serve<'s>(
        self,
        threads: &'s Scope<'s, '_>,
        guest: &'s Arc<Guest>,
        ended: &'s AtomicBool,
        given: Receiver<Option<Vec<u8>>>,
    ) -> Reading<'s> {
        if let Some((reads, writes)) = self.input {
            // The program alone has it from here on, so its end is heard.
            drop(reads);
            let guest = Arc::clone(guest);
            // Nobody waits for this one: what the program started may keep the pipe and never read.
            std::thread::spawn(move || feed(writes, &guest, &given));
        }
        let mut reading = Reading::default();
        for (pipe, stream) in [(self.output, Stream::Output), (self.error, Stream::Error)] {
            if let Some((reads, writes)) = pipe {
                let carry = move || carry(reads, stream, guest, ended);
                reading.threads.push(threads.spawn(carry));
                reading.writes.push(writes);
            }
        }
        reading
    }
}

/// The output of a program on its way to the guest.
#[derive(Default)]
struct Reading<'s> {
    /// This side's copies of the program's ends. While they are open, no pipe ends by itself: what
    /// the program started may have one of its own for long after the program.
    writes: Vec<File>,
    threads: Vec<ScopedJoinHandle<'s, ()>>,
}

impl Reading<'_> {
    /// Waits until all that was written before the program's end is with the guest.
    fn finish(mut self) {
        for writes in &mut self.writes {
            // Nothing, written to a pipe, is read there as nothing: it wakes the reader once all
            // that came before was read.
            let _ = writes.write(&[]);
        }
        for thread in self.threads {
            let _ = thread.join();
        }
    }
}

/// Gives the program what the guest sends for its input, one piece each time it took the last.
fn feed(mut writes: File, guest: &Guest, given: &Receiver<Option<Vec<u8>>>) {
    while guest.tell(Body::WantInput(WantInput {})) {
        match given.recv() {
            Ok(Some(data)) if writes.write_all(&data).is_ok() => {}
            // The input's end, the program's, or the guest's.
            _ => return,
        }
    }
}

/// Carries what the program writes to `stream`.
fn carry(mut reads: File, stream: Stream, guest: &Guest, ended: &AtomicBool) {
    let mut buffer = vec![0; PIECE];
    // How much there still is, once the program ended.
    let mut left: Option<usize> = None;
    while left != Some(0) {
        let room = left.map_or(PIECE, |left| left.min(PIECE));
        match reads.read(&mut buffer[..room]) {
            // A program may write nothing too, so only what is there then is the rest.
            Ok(0) if left.is_none() && ended.load(Ordering::Acquire) => left = Some(there(&reads)),
            Ok(0) => {}
            Ok(length) => {
                if !guest.output(stream, buffer[..length].to_vec()) {
                    return;
                }
                left = left.map(|left| left - length);
            }
            Err(_) => return,
        }
    }
}

/// How many bytes wait in a pipe.
fn there(reads: &File) -> usize {
    let mut bytes = 0;
    // SAFETY: an open pipe, and a value to fill. Nothing is read.
    let known = unsafe {
        PeekNamedPipe(
            reads.as_raw_handle(),
            null_mut(),
            0,
            null_mut(),
            &mut bytes,
            null_mut(),
        )
    };
    if known == 0 {
        return 0;
    }
    bytes as usize
}

/// Carries what the console shows. `seen` says that the guest has a terminal for it, and `answers`
/// that this one says what the console asks.
fn show(guest: &Guest, console: &PseudoConsole, mut screen: File, seen: bool, answers: bool) {
    let mut buffer = vec![0; PIECE];
    let mut filter = Answers::default();
    // What was shown until the console asked for the cursor.
    let mut before = Some(Vec::new());
    // It is read to its end, also when nobody sees it: the console waits for that.
    let mut there = seen;
    while let Ok(length @ 1..) = screen.read(&mut buffer) {
        let shown = &buffer[..length];
        if answers {
            there = there && guest.output(Stream::Console, shown.to_vec());
            if let Some(all) = &mut before {
                all.extend_from_slice(shown);
                if asks_for_the_cursor(all) {
                    console.answer_for_the_terminal();
                    before = None;
                }
            }
        } else {
            let (passed, answer) = filter.pass(shown);
            if !answer.is_empty() {
                console.type_in(&answer);
            }
            there = there && (passed.is_empty() || guest.output(Stream::Console, passed));
        }
    }
    let rest = filter.rest();
    if there && !rest.is_empty() {
        guest.output(Stream::Console, rest);
    }
}

/// Takes what the guest sends until it leaves, or says what it may not.
fn listen(
    connection: &mut dyn Connection,
    console: Option<&PseudoConsole>,
    typed: &SyncSender<Option<Vec<u8>>>,
) {
    let mut frame = || decode(&connection.recv(None).ok()?).ok();
    while let Some(body) = frame() {
        let input = match body {
            Body::Input(input) => Some(input.data),
            Body::InputEnd(_) => None,
            Body::ConsoleInput(input) => {
                console.inspect(|console| console.type_in(&input.data));
                continue;
            }
            Body::ConsoleSize(size) => {
                console.inspect(|console| console.resize(size.rows, size.cols));
                continue;
            }
            Body::Interrupt(_) => {
                console.inspect(|console| console.interrupt());
                continue;
            }
            _ => return,
        };
        // More than was wanted. For a program that takes no more it is nothing.
        if let Err(TrySendError::Full(_)) = typed.try_send(input) {
            return;
        }
    }
}

/// Whether the program is made for a console, by what its file says of it. One that cannot be read
/// is started as if it were: Windows then says what is wrong with it.
fn is_for_a_console(program: &Path) -> bool {
    /// `IMAGE_SUBSYSTEM_WINDOWS_GUI`.
    const FOR_WINDOWS: [u8; 2] = [2, 0];
    subsystem(program).map_or(true, |subsystem| subsystem != FOR_WINDOWS)
}

fn subsystem(program: &Path) -> io::Result<[u8; 2]> {
    /// Where the file says where its header is, and where the header has the subsystem.
    const HEADER: u64 = 0x3c;
    const SUBSYSTEM: u64 = 24 + 68;
    let mut file = File::open(program)?;
    let (mut at, mut subsystem) = ([0; 4], [0; 2]);
    file.seek(SeekFrom::Start(HEADER))?;
    file.read_exact(&mut at)?;
    file.seek(SeekFrom::Start(
        u64::from(u32::from_le_bytes(at)) + SUBSYSTEM,
    ))?;
    file.read_exact(&mut subsystem)?;
    Ok(subsystem)
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsl_run_protocol::types::Input;
    use dsx_transport::memory::connection_pair;

    fn system(name: &str) -> String {
        format!(r"{}\System32\{name}", std::env::var("SystemRoot").unwrap())
    }

    /// What the guest gets of a program with these words: its output, its errors and its last word.
    fn run_with(name: &str, words: &str, input: &[u8]) -> (Vec<u8>, Vec<u8>, Body) {
        let (host, mut guest) = connection_pair();
        let asked = RunProgram {
            name: name.into(),
            ..RunProgram::default()
        };
        let line = Line {
            program: system(name),
            line: format!("{name} {words}"),
            folder: Ok(std::env::temp_dir().to_str().unwrap().into()),
            variables: vec![("DSL_WORD".into(), "passed".into())],
        };
        let runs = std::thread::spawn(move || run(Box::new(host), &asked, line));
        let (mut output, mut error) = (Vec::new(), Vec::new());
        let mut input = [Some(input.to_vec()), None].into_iter();
        let last = loop {
            match decode(&guest.recv(None).unwrap()).unwrap() {
                Body::Started(started) => assert!(!started.uses_console),
                Body::WantInput(_) => {
                    let body = match input.next().flatten() {
                        Some(data) => Body::Input(Input { data }),
                        None => Body::InputEnd(dsl_run_protocol::types::InputEnd {}),
                    };
                    // A program may have ended without reading.
                    let _ = guest.send(&encode(body));
                }
                Body::Output(said) if said.stream() == Stream::Output => output.extend(said.data),
                Body::Output(said) => error.extend(said.data),
                last => break last,
            }
        };
        drop(guest);
        runs.join().unwrap();
        (output, error, last)
    }

    #[test]
    fn l_fr18_the_exit_code_and_the_streams_are_the_programs() {
        let words = "/c echo %DSL_WORD%& echo wrong>&2& exit 3";
        let (output, error, last) = run_with("cmd.exe", words, b"");
        assert_eq!(last, Body::Exited(Exited { code: 3 }));
        assert_eq!(output, b"passed\r\n");
        assert_eq!(error, b"wrong\r\n");
    }

    #[test]
    fn l_fr18_a_pipe_reaches_the_program_to_its_end() {
        let (output, _, last) = run_with("findstr.exe", "hi", b"no\nhi there\n");
        assert_eq!(last, Body::Exited(Exited { code: 0 }));
        assert_eq!(String::from_utf8(output).unwrap().trim_end(), "hi there");
    }

    #[test]
    fn l_fr18_long_output_is_whole_before_the_exit_code() {
        let words = "/c for /l %i in (1,1,20000) do @echo %i";
        let (output, _, last) = run_with("cmd.exe", words, b"");
        assert_eq!(last, Body::Exited(Exited { code: 0 }));
        let text = String::from_utf8(output).unwrap();
        assert_eq!(text.lines().count(), 20000);
        assert_eq!(text.lines().last(), Some("20000"));
    }

    #[test]
    fn l_fr18_a_program_that_is_not_there_is_refused_as_shells_do() {
        let (_, _, last) = run_with("no-such-program.exe", "", b"");
        let Body::Refused(refused) = last else {
            panic!("{last:?}");
        };
        assert_eq!(refused.code, NOT_FOUND);
    }

    #[test]
    fn l_fr18_a_program_for_windows_is_known_by_its_file() {
        assert!(is_for_a_console(Path::new(&system("cmd.exe"))));
        assert!(!is_for_a_console(Path::new(&system("wscript.exe"))));
        assert!(is_for_a_console(Path::new(&system("no-such.exe"))));
    }
}
