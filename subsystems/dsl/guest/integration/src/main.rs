//! What a distribution's units run: `dsl-integration open`, `start <program> [<argument>]...`,
//! `sound`, `installed` and `starts`.

use std::process::ExitCode;

#[cfg(target_os = "linux")]
fn main() -> ExitCode {
    let words: Vec<std::ffi::OsString> = std::env::args_os().skip(1).collect();
    let done = match words
        .split_first()
        .map(|(word, rest)| (word.to_str(), rest))
    {
        Some((Some("open"), [])) => dsl_integration::open::main(),
        Some((Some("start"), line)) => dsl_integration::open::session(line),
        Some((Some("sound"), [])) => sound(),
        Some((Some("installed"), [])) => {
            dsl_integration::installed::main();
            Ok(())
        }
        Some((Some("starts"), not_these)) => dsl_integration::starts::main(not_these),
        _ => Err(
            "usage: dsl-integration open | start <program> [<argument>]... | sound | installed | starts [<unit>]..."
                .into(),
        ),
    };
    match done {
        Ok(()) => ExitCode::SUCCESS,
        Err(why) => {
            eprintln!("dsl-integration: {why}");
            ExitCode::FAILURE
        }
    }
}

/// Serves the apps that connect to the socket systemd listens on, and ends with the last one:
/// systemd starts this program again for the next.
#[cfg(target_os = "linux")]
fn sound() -> Result<(), String> {
    use dsl_integration::sound::server::{Host, Server};
    use std::os::fd::{AsRawFd, FromRawFd};
    use std::os::unix::net::UnixListener;
    use std::sync::{Arc, Mutex, PoisonError};

    fn link(name: &str) -> Result<Box<dyn dsx_transport::Connection>, String> {
        dsx_transport::host_link::link(name)
            .map_err(|error| error.to_string())?
            .map(dsx_transport::host_link::framed)
            .ok_or_else(|| format!("the kernel has no {name} of the host's"))
    }

    // The first descriptor systemd passes is 3.
    if std::env::var("LISTEN_FDS").as_deref() != Ok("1") {
        return Err("systemd gave no socket to serve".into());
    }
    // SAFETY: the descriptor systemd passed, which nothing else in this program has.
    let listener = unsafe { UnixListener::from_raw_fd(3) };
    listener
        .set_nonblocking(true)
        .map_err(|error| error.to_string())?;
    // The guest's first program says which one this is as it starts it.
    let distribution = std::fs::read_to_string("/run/dsl/id").unwrap_or_default();
    let host = Host {
        sound: || link("audio"),
        apps: || link(dsl_integration_protocol::SOUND_LINK),
    };
    let server = Server::new(host, distribution.trim());
    server.follow_speakers();
    let clients = Arc::new(Mutex::new(0usize));
    loop {
        let mut wanted = libc::pollfd {
            fd: listener.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        // SAFETY: one structure, which lives through the call.
        unsafe { libc::poll(&mut wanted, 1, -1) };
        // An app is taken and counted in one step, so the last one's end never ends this
        // program with a new one in hand; one that waits stays with systemd.
        let mut count = clients.lock().unwrap_or_else(PoisonError::into_inner);
        let Ok((socket, _)) = listener.accept() else {
            continue;
        };
        *count += 1;
        drop(count);
        let (server, clients) = (Arc::clone(&server), Arc::clone(&clients));
        std::thread::spawn(move || {
            if socket.set_nonblocking(false).is_ok() {
                server.serve(socket);
            }
            let mut count = clients.lock().unwrap_or_else(PoisonError::into_inner);
            *count -= 1;
            if *count == 0 {
                std::process::exit(0);
            }
        });
    }
}

#[cfg(not(target_os = "linux"))]
fn main() -> ExitCode {
    eprintln!("dsl-integration is a program of DSL's Linux guest, and runs only there");
    ExitCode::FAILURE
}
