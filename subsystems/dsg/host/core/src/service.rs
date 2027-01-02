//! The service: it runs the guest's kernel, takes `dsg`'s requests for shells, and ends with the kernel once
//! the last shell closed. Nothing of DSG runs then.

use std::fs::File;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::time::Duration;

use dsg_guest_protocol::types::OpenShell;
use dsg_guest_protocol::{decode as decode_guest, Body as Guest, LINK, SCHEMA_HASH};
use dsx_files::blank_disk;
use dsx_files::lock::Lock;
use dsx_process::exit_code;
use dsx_process::link_listener::{Carries, LinkListener};
use dsx_process::shell_client;
use dsx_protocol::host_api::types::{
    self, envelope::Body, request, response, Done, Error, ErrorCode, Response, Role,
};
use dsx_protocol::host_api::{decode, local_hello, send, service_accept};
use dsx_transport::accept_wait::accept_until_stopped;
use dsx_transport::{Connection, Listener, Stop};

use crate::places;
use crate::shells::{Opened, Shells};

/// How long a program may take to say who it is and what it wants, which it does at once.
const FIRST_WORD: Duration = Duration::from_secs(5);

/// What a terminal is when the one of the host does not say: what the terminal programs of both hosts are.
const TERMINAL: &str = "xterm-256color";

/// 1 GiB, which the host gives as it is touched, and 512 GiB of addresses, as on a Mac: the kernel sets
/// some aside for each kind of its objects, and addresses are not memory.
const MEMORY: &str = "1024";
const ADDRESSES: &str = "524288";

/// What the guest is told: its root, the user's disk, and the program that its first process starts, which
/// connects to this service. `programs` and `state` are folders that the kernel's program is given.
const GUEST_WORDS: [&str; 5] = [
    "rd=disk0",
    "hosted_disk=disk0=programs/dsg-system",
    "hosted_disk_writable=disk1=state/data.hfs",
    "dsg.data=disk1",
    "dsg.run=/usr/libexec/dsg-shells",
];

/// More words for the guest's kernel, for whoever looks for a fault in it.
pub const ALSO: &str = "DSG_KERNEL_WORDS";

/// The most that the user's files may take. The host's file has holes, and takes room for what is there.
const DATA_SIZE: u64 = 1 << 38;

/// The files of an installation that the kernel is started from, all in one folder.
pub struct Programs {
    pub kernel: PathBuf,
    pub xnu: PathBuf,
    pub system: PathBuf,
    /// What a user's disk begins as.
    pub data: PathBuf,
}

impl Programs {
    /// Those in `folder`, or which one is missing.
    pub fn beside(folder: &Path) -> Result<Programs, String> {
        let at = |name: &str| {
            let path = folder.join(name);
            match path.is_file() {
                true => Ok(path),
                false => Err(format!("DSG's installation is without {}", path.display())),
            }
        };
        Ok(Programs {
            kernel: at(&format!("dsg-kernel{}", std::env::consts::EXE_SUFFIX))?,
            xnu: at("dsg-xnu")?,
            system: at("dsg-system")?,
            data: at("dsg-data")?,
        })
    }

    /// What the kernel's program is started with, for a guest that reaches this service at `place` and has
    /// the user's disk in `state`.
    fn arguments(&self, state: &Path, place: &str) -> Vec<String> {
        let also = std::env::var(ALSO).map_or(String::new(), |words| format!(" {words}"));
        let programs = self.system.parent().unwrap_or(Path::new(""));
        let shared = [("programs", programs), ("state", state)];
        let link = format!("{LINK}={place}");
        let words = [
            "--memory",
            MEMORY,
            "--map-range",
            ADDRESSES,
            "--link",
            &link,
        ];
        let folders = (shared.iter())
            .flat_map(|(name, path)| ["--folder".to_owned(), format!("{name}={}", path.display())]);
        (words.map(str::to_owned).into_iter())
            .chain(folders)
            .chain([self.xnu.to_string_lossy().into_owned()])
            // The guest's words are one of the kernel's program.
            .chain([GUEST_WORDS.join(" ") + &also])
            .collect()
    }
}

/// Makes the user's disk at the first start. It is whole before it has its name.
fn make_disk(programs: &Programs, state: &Path) -> Result<(), String> {
    let disk = places::data(state);
    if disk.exists() {
        return Ok(());
    }
    let said = |why: std::io::Error| format!("{}: {why}", disk.display());
    let begun = disk.with_extension("new");
    match std::fs::remove_file(&begun) {
        Err(why) if why.kind() != std::io::ErrorKind::NotFound => return Err(said(why)),
        _ => {}
    }
    let mut file = blank_disk::begin(&begun).map_err(said)?;
    std::io::copy(&mut File::open(&programs.data).map_err(said)?, &mut file)
        .and_then(|_| file.set_len(DATA_SIZE))
        .and_then(|()| file.sync_all())
        .map_err(said)?;
    drop(file);
    std::fs::rename(&begun, &disk).map_err(said)
}

fn start_kernel(programs: &Programs, state: &Path, place: &str) -> Result<Child, String> {
    make_disk(programs, state)?;
    let log = places::kernel_log(state);
    let said = |why: std::io::Error| format!("{}: {why}", log.display());
    let out = File::create(&log).map_err(said)?;
    let errors = out.try_clone().map_err(said)?;
    let mut command = Command::new(&programs.kernel);
    command
        .args(programs.arguments(state, place))
        .stdin(Stdio::null())
        .stdout(out)
        .stderr(errors);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        /// Without a console window of its own.
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    (command.spawn()).map_err(|why| format!("{} did not start: {why}", programs.kernel.display()))
}

/// Runs the user's guest until its last shell closed. `tell` tells whoever started this that the service
/// takes requests, or why it does not, and gives the connection to them.
pub fn run(
    state: &Path,
    folder: &Path,
    tell: impl FnOnce(Result<(), &str>) -> Option<Box<dyn Connection>>,
) -> Result<(), String> {
    let prepared = prepare(state, folder);
    let (programs, listener, guests, place) = match prepared {
        // Another service was faster, and takes the requests.
        Ok(None) => {
            tell(Ok(()));
            return Ok(());
        }
        Ok(Some(prepared)) => prepared,
        Err(why) => {
            tell(Err(&why));
            return Err(why);
        }
    };
    let shells = Arc::new(Shells::default());
    let closed = Stop::new();
    // The guest writes what it has to its disk as it ends, and then this does too.
    #[cfg(unix)]
    {
        let (shells, closed) = (Arc::clone(&shells), closed.clone());
        dsx_process::session_end::listen(move || {
            shells.end("DSG shut down");
            closed.stop();
        });
    }
    let first = shells.hold();
    let starter = tell(Ok(()));
    std::thread::scope(|scope| {
        // Whoever started this has no shell yet, and may leave without one.
        let (held_by, at_last) = (&shells, &closed);
        scope.spawn(move || {
            if let Some(mut starter) = starter {
                while starter.recv(None).is_ok() {}
            }
            drop(first);
            stop_after_the_last(held_by, at_last);
        });
        let taking = {
            let (shells, closed) = (Arc::clone(&shells), closed.clone());
            scope.spawn(move || take_requests(listener, &shells, &closed))
        };
        let guests = {
            let (shells, closed) = (Arc::clone(&shells), closed.clone());
            scope.spawn(move || take_guests(guests, &shells, &closed))
        };
        // The kernel of the service before may still write to its disk.
        let ended = Lock::wait(&places::running(state))
            .map_err(|why| format!("waiting for the DSG before: {why}"))
            .and_then(|lock| {
                places::forget(state, &place);
                let mut kernel = start_kernel(&programs, state, &place)?;
                let status = kernel.wait().map_err(|why| why.to_string())?;
                // Restarting is an end like any other: the next shell starts the guest.
                if status.success() || status.code() == Some(exit_code::RESTARTED.into()) {
                    drop(lock);
                    return Ok(());
                }
                // Before the next one begins its own.
                let (log, kept) = (places::kernel_log(state), places::failed_log(state));
                let says = std::fs::rename(&log, &kept).map_or(log, |()| kept);
                drop(lock);
                Err(format!(
                    "the guest's kernel ended with {status}; {} says why",
                    says.display()
                ))
            });
        let why = ended.as_ref().err().map_or("DSG shut down", String::as_str);
        shells.end(why);
        closed.stop();
        let _ = (taking.join(), guests.join());
        ended
    })
}

type Prepared = (Programs, LinkListener, LinkListener, String);

fn prepare(state: &Path, folder: &Path) -> Result<Option<Prepared>, String> {
    #[cfg(windows)]
    if dsx_process::hypervisor::usable().is_err() {
        return Err(dsx_process::hypervisor::explain(&"DSG needs it"));
    }
    let programs = Programs::beside(folder)?;
    places::make_folders(state).map_err(|why| format!("{}: {why}", state.display()))?;
    let service = places::place(state, places::SERVICE);
    let Ok(listener) = LinkListener::bind(&service, Carries::Frames, None) else {
        return Ok(None);
    };
    // Each service has a place of its own for its guest: the one before may still have connections.
    let place = places::place(state, &format!("{}-{}", places::GUEST, std::process::id()));
    let guests = LinkListener::bind(&place, Carries::Frames, None)
        .map_err(|why| format!("{place}: {why}"))?;
    Ok(Some((programs, listener, guests, place)))
}

/// `dsg`'s requests, each on a thread of its own.
fn take_requests(mut listener: LinkListener, shells: &Arc<Shells>, closed: &Stop) {
    let served = accept_until_stopped(
        &mut listener,
        closed,
        |why| eprintln!("dsg-hostd: a program could not connect: {why}"),
        |connection, hold| {
            let (shells, closed) = (Arc::clone(shells), closed.clone());
            std::thread::spawn(move || {
                serve(connection, &shells, &closed);
                drop(hold);
            });
        },
    );
    if let Err(why) = served {
        eprintln!("dsg-hostd: no more requests are taken: {why}");
    }
}

/// One program's connection: a request, and then the shell it asked for.
fn serve(mut connection: Box<dyn Connection>, shells: &Shells, closed: &Stop) {
    let hello = local_hello(Role::Service, env!("CARGO_PKG_VERSION"));
    if service_accept(&mut *connection, &hello, FIRST_WORD).is_err() {
        return;
    }
    let Ok(frame) = connection.recv(Some(FIRST_WORD)) else {
        return;
    };
    let Ok(Some(Body::Request(request))) = decode(&frame).map(|envelope| envelope.body) else {
        return;
    };
    // The guest ends already: the connection closes without an answer, and the program starts anew.
    let Some(held) = shells.hold() else {
        return;
    };
    let id = request.id;
    let opened = match request.body {
        Some(request::Body::OpenShell(asked)) => shells.open(wanted(asked)),
        _ => Err("DSG opens shells and nothing else yet".to_owned()),
    };
    let (body, shell) = answer(opened);
    let response = Response {
        id,
        body: Some(body),
    };
    let told = send(&mut *connection, Body::Response(response));
    if let (Some(shell), Ok(())) = (shell, told) {
        // Either side may leave at any time.
        let _ = shell_client::pass(connection, shell, "DSG shut down");
    }
    drop(held);
    stop_after_the_last(shells, closed);
}

/// Takes no requests any more once the guest is to end. Who asks from then on is the next service's.
fn stop_after_the_last(shells: &Shells, closed: &Stop) {
    if shells.hold().is_none() {
        closed.stop();
    }
}

fn answer(opened: Opened) -> (response::Body, Option<Box<dyn Connection>>) {
    match opened {
        Ok(shell) => (response::Body::Done(Done {}), Some(shell)),
        Err(detail) => {
            let code = ErrorCode::Unavailable as i32;
            (response::Body::Error(Error { code, detail }), None)
        }
    }
}

fn wanted(asked: types::OpenShell) -> OpenShell {
    OpenShell {
        shell: 0,
        command: asked.command,
        rows: asked.rows,
        cols: asked.cols,
        pty: asked.pty,
        terminal: TERMINAL.to_owned(),
    }
}

/// The guest's connections: that of its first process, and one for each shell.
fn take_guests(mut listener: LinkListener, shells: &Arc<Shells>, closed: &Stop) {
    let _closing = closed.close_on_stop(listener.closer());
    while let Ok(connection) = listener.accept(None) {
        let shells = Arc::clone(shells);
        std::thread::spawn(move || hear_guest(connection, &shells));
    }
}

fn hear_guest(mut connection: Box<dyn Connection>, shells: &Shells) {
    let Ok(frame) = connection.recv(Some(FIRST_WORD)) else {
        return;
    };
    match decode_guest(&frame) {
        Ok(Guest::ShellOpened(opened)) => shells.opened(opened.shell, Ok(connection)),
        Ok(Guest::Hello(hello)) if hello.schema_hash == SCHEMA_HASH => {
            let Some(sender) = connection.try_clone_sender() else {
                return shells.end("the guest's connection cannot be shared");
            };
            shells.guest_is_there(sender);
            while let Ok(frame) = connection.recv(None) {
                if let Ok(Guest::ShellNotOpened(not)) = decode_guest(&frame) {
                    shells.opened(not.shell, Err(not.failure));
                }
            }
            shells.end("the guest ended");
        }
        Ok(Guest::Hello(_)) => shells.end("the guest's system is of another version than DSG"),
        _ => eprintln!("dsg-hostd: a connection of the guest said nothing that is known"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn programs(folder: &Path) -> Programs {
        Programs {
            kernel: folder.join("dsg-kernel"),
            xnu: folder.join("dsg-xnu"),
            system: folder.join("dsg-system"),
            data: folder.join("dsg-data"),
        }
    }

    #[test]
    fn g_fr1_the_kernel_is_told_the_system_the_users_disk_and_the_way_to_the_service() {
        let words = programs(Path::new("here")).arguments(Path::new("there"), "place");
        let given: Vec<_> = words.iter().map(std::ffi::OsString::from).collect();
        let parsed = dsx_process::programs::Command::parse(given);
        assert!(parsed.is_some(), "{words:?}");
        for word in ["dsg=place", "programs=here", "state=there"] {
            assert!(words.iter().any(|one| one == word), "{word} in {words:?}");
        }
        assert_eq!(words.last(), Some(&GUEST_WORDS.join(" ")));
        let name = places::data(Path::new("there"));
        let named = format!("state/{}", name.file_name().unwrap().to_string_lossy());
        assert!(GUEST_WORDS.iter().any(|word| word.ends_with(&named)));
        let missing = Programs::beside(Path::new("nowhere")).err().unwrap();
        assert!(missing.contains("dsg-kernel"), "{missing}");
    }

    #[test]
    fn g_fr1_the_users_disk_is_made_once_and_then_kept() {
        let folder = std::env::temp_dir().join(format!("dsg-disk-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let programs = programs(&folder);
        std::fs::write(&programs.data, b"begins").unwrap();
        // What a start that was broken off left.
        std::fs::write(places::data(&folder).with_extension("new"), b"half").unwrap();
        make_disk(&programs, &folder).unwrap();
        let disk = std::fs::OpenOptions::new();
        let mut disk = { disk }
            .read(true)
            .write(true)
            .open(places::data(&folder))
            .unwrap();
        assert_eq!(disk.metadata().unwrap().len(), DATA_SIZE);
        std::io::Write::write_all(&mut disk, b"user").unwrap();
        make_disk(&programs, &folder).unwrap();
        let mut begins = [0; 6];
        let mut again = File::open(places::data(&folder)).unwrap();
        std::io::Read::read_exact(&mut again, &mut begins).unwrap();
        assert_eq!(&begins, b"userns");
        drop((disk, again));
        std::fs::remove_dir_all(folder).unwrap();
    }
}
