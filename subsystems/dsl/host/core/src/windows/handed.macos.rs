//! The connections as programs of a Mac hand them to each other: beside a message over their socket. launchd
//! runs the window manager, which can then give the apps' window programs their pictures as nobody else's.

use std::fs::File;
use std::io;
use std::os::fd::{AsFd, OwnedFd};
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use dsx_files::passing::Passing;
use dsx_process::link_listener::{handed, peer_process, Carries, LinkListener};
use dsx_transport::accept_wait::accept_each;
use dsx_transport::{Closer, Connection, Listener, Stop};
use dsx_window::wm::program_end::{End, ProgramWatch};

use super::{beside, followed, own_place, Shows, ENDS, STARTS};
use crate::layout;
use crate::looking::Looking;
use crate::starting::launch::{self, Job};
use crate::windows::names::{FROM_ARGUMENT, MANAGER, PICTURES_ARGUMENT, STATE_ARGUMENT};

/// What the window managers' jobs begin with. Each start has a name of its own: launchd still knows the job
/// before it for a moment after it ended.
const JOBS: &str = "org.thisisthepy.dsl.wm.";

/// What a distribution's compositor connected for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum Calls {
    /// To have its windows shown.
    Windows,
    /// To say which picture is a window's next frame.
    Frames,
    /// To share the memory of one picture.
    Pictures,
}

impl Calls {
    const ALL: [Calls; 3] = [Calls::Windows, Calls::Frames, Calls::Pictures];
}

/// The window manager that runs.
pub struct Manager {
    link: Passing,
    closer: Closer,
    process: u32,
    job: String,
}

impl Drop for Manager {
    fn drop(&mut self) {
        self.closer.close();
    }
}

fn file_of(stream: &UnixStream) -> io::Result<File> {
    stream.as_fd().try_clone_to_owned().map(File::from)
}

impl Shows for Manager {
    type What = Calls;
    type Given = UnixStream;

    fn start(state: &Path, stop: &Stop, looking: &Arc<Looking>) -> Result<Manager, String> {
        let said = |what: &str, why: &dyn std::fmt::Display| format!("{what}: {why}");
        let (place, mut listener) = own_place(state)?;
        let _stopping = stop.close_on_stop(listener.closer());
        // Of the place, whose name is this start's own.
        let own = place.rsplit(['/', '.']).next().unwrap_or_default();
        let job = format!("{JOBS}{own}");
        let words = [
            (STATE_ARGUMENT, state.to_string_lossy().into_owned()),
            (FROM_ARGUMENT, place.clone()),
            (PICTURES_ARGUMENT, job.clone()),
        ];
        let arguments: Vec<String> = (words.into_iter())
            .flat_map(|(name, value)| [name.to_owned(), value])
            .collect();
        launch::run(
            &Job {
                name: &job,
                program: &beside(MANAGER)?,
                arguments: &arguments,
                service: Some(&job),
            },
            &layout::manager_job(state),
        )
        .map_err(|why| said("it does not start", &why))?;
        let linked = (listener.accept_stream(Some(STARTS)))
            .map_err(|why| said("it does not answer", &why))
            .and_then(|stream| {
                let failed = |why: io::Error| said("its connection is not one", &why);
                let process = peer_process(&stream).map_err(failed)?;
                let link = Passing::new(stream.try_clone().map_err(failed)?);
                let (_, closer) = followed(handed(stream, Carries::Frames), looking)?;
                Ok((link, closer, process))
            });
        match linked {
            Ok((link, closer, process)) => Ok(Manager {
                link,
                closer,
                process,
                job,
            }),
            Err(why) => {
                launch::forget(&job);
                Err(why)
            }
        }
    }

    fn hand(&mut self, what: Calls, given: &UnixStream, _kernel: &str) -> Result<(), String> {
        let file = file_of(given).map_err(|why| why.to_string())?;
        (self.link.send(&[what as u8], Some(&file))).map_err(|why| why.to_string())
    }

    fn ended(self) {
        self.closer.close();
        let ended = |wait: Duration| ProgramWatch::follow(self.process).end(wait);
        if matches!(ended(ENDS), End::Running) {
            if let Ok(process) = i32::try_from(self.process) {
                // SAFETY: a plain call. The process is the window manager still, as it did not end.
                unsafe { libc::kill(process, libc::SIGKILL) };
            }
        }
        // launchd lists it until the user signs out otherwise.
        launch::forget(&self.job);
    }
}

/// The way to the window manager.
pub type Hands = super::HandsTo<Manager>;

/// Hands every connection to `guests`, each for `what`, to the window manager, until [`Hands::stop`].
pub fn hand_all(guests: &mut LinkListener, what: Calls, hands: &Hands) {
    let say = |why: &dyn std::fmt::Display| {
        eprintln!("dsl-hostd: a distribution's apps have no windows: {why}")
    };
    let ended = accept_each(
        guests,
        |guests| guests.accept_stream(None),
        hands.over(),
        |why| say(why),
        |stream, _| {
            // The guest's compositor sees its connection end, and calls again.
            if let Err(why) = hands.hand(what, &stream, "") {
                say(&why);
            }
        },
    );
    if let Err(why) = ended {
        say(&why);
    }
}

/// What the service handed to this process in one message.
pub fn taken(message: &[u8], file: Option<File>) -> Option<(Calls, UnixStream)> {
    let [what] = message else {
        return None;
    };
    let what = *Calls::ALL.get(usize::from(*what))?;
    Some((what, UnixStream::from(OwnedFd::from(file?))))
}

/// The connection of a stream that was handed to this process.
pub fn connection(stream: UnixStream) -> io::Result<Box<dyn Connection>> {
    Ok(handed(stream, Carries::Frames))
}

#[cfg(test)]
mod tests {
    use super::super::Handed;
    use super::*;

    #[test]
    fn l_fr4_a_connection_goes_on_in_the_program_it_is_handed_to() {
        let (guest, service) = UnixStream::pair().unwrap();
        let (to, from) = UnixStream::pair().unwrap();
        // What the guest said before it was handed over is not lost.
        let mut guest = handed(guest, Carries::Frames);
        guest.send(b"window").unwrap();
        let file = file_of(&service).unwrap();
        (Passing::new(to).send(&[Calls::Windows as u8], Some(&file))).unwrap();
        drop((service, file));

        let (message, file) = Passing::new(from).receive().unwrap().unwrap();
        let (what, stream) = taken(&message, file).unwrap();
        assert_eq!(what, Calls::Windows);
        let (hand, streams) = dsx_protocol::queue::channel();
        hand.send(stream).unwrap();
        let mut here = Handed::new(streams).accept(None).unwrap();
        assert_eq!(here.recv(None).unwrap(), b"window");
        here.send(b"shown").unwrap();
        assert_eq!(guest.recv(None).unwrap(), b"shown");
    }

    #[test]
    fn l_fr4_what_is_no_connection_is_not_taken() {
        for (at, what) in Calls::ALL.into_iter().enumerate() {
            assert_eq!(what as usize, at);
            assert!(taken(&[what as u8], None).is_none());
        }
        let file = || Some(File::open("/dev/null").unwrap());
        assert!(taken(&[], file()).is_none());
        assert!(taken(&[9], file()).is_none());
        assert!(taken(&[0, 0], file()).is_none());
    }
}
