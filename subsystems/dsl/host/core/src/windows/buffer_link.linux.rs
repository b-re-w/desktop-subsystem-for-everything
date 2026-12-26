//! The GPU buffers of the guests' windows. On a Linux host an app draws on the GPU itself, so
//! its buffers are the host's: the kernel hands each one's descriptor over with the message that
//! describes it, and the desktop shows them as they are.

use std::io;
use std::os::fd::OwnedFd;
use std::path::Path;
use std::sync::Arc;
use std::thread::JoinHandle;

use dsl_windows_protocol::types::{buffer_message::Body, WindowFrame, WindowImage};
use dsl_windows_protocol::{check, decode_buffer_message, local_hello, LONGEST_BUFFER_MESSAGE};
use dsx_files::passing::Passing;
use dsx_process::link_listener::{Carries, LinkListener};
use dsx_transport::accept_wait::serve_each;
use dsx_transport::{Stop, TransportError};

use crate::channels::{self, Caller};

#[derive(Debug)]
pub enum BufferEvent {
    /// An image a window's frames will be in.
    Image(WindowImage, OwnedFd),
    /// No frame will be in this image again.
    Gone {
        display: u32,
        image: u32,
    },
    Frame(WindowFrame),
}

pub trait Shows: Send + Sync + 'static {
    fn show(&self, event: BufferEvent);
}

/// Where the guests' compositors hand their buffers in. The socket goes with it.
pub struct Buffers {
    ends: Stop,
    taking: Option<JoinHandle<()>>,
}

impl Buffers {
    /// Takes the buffers of every compositor that connects to `place`, until this is dropped.
    pub fn take(place: &Path, shows: Arc<dyn Shows>) -> Result<Buffers, String> {
        let place = place.to_string_lossy();
        let listener = channels::bind(&place, Carries::Frames, Caller::Guest)?;
        let ends = Stop::new();
        let over = ends.clone();
        let taking = std::thread::Builder::new()
            .name("dsl-buffers".into())
            .spawn(move || accept(listener, &over, shows))
            .map_err(|why| format!("{place}: {why}"))?;
        Ok(Buffers {
            ends,
            taking: Some(taking),
        })
    }
}

impl Drop for Buffers {
    fn drop(&mut self) {
        self.ends.stop();
        if let Some(taking) = self.taking.take() {
            let _ = taking.join();
        }
    }
}

fn accept(mut listener: LinkListener, over: &Stop, shows: Arc<dyn Shows>) {
    let failed = |why: &TransportError| {
        if *why != TransportError::Closed {
            eprintln!("dsl-hostd: a distribution's pictures are not taken: {why}");
        }
    };
    let serve = move |_hold, link| {
        if let Err(error) = read(link, &*shows) {
            eprintln!("dsl-hostd: a distribution's pictures end: {error}");
        }
    };
    let (accept, name) = (LinkListener::accept_passing, "dsl-buffers-guest");
    if let Err(why) = serve_each(&mut listener, accept, over, name, failed, serve) {
        eprintln!("dsl-hostd: no more pictures are taken from the distributions: {why}");
    }
}

fn read(mut link: Passing, shows: &dyn Shows) -> io::Result<()> {
    let mut greeted = false;
    while let Some((message, file)) = link.receive()? {
        if message.len() > LONGEST_BUFFER_MESSAGE {
            return Err(io::Error::other("a message longer than any there is"));
        }
        let body =
            decode_buffer_message(&message).map_err(|error| io::Error::other(error.to_string()))?;
        match body {
            Body::Hello(hello) => {
                check(&hello, &local_hello("dsl-hostd", ""))
                    .map_err(|(_, detail)| io::Error::other(detail))?;
                greeted = true;
            }
            _ if !greeted => {
                return Err(io::Error::other("the first message was not a Hello"));
            }
            Body::Image(image) if image.planes.is_empty() => shows.show(BufferEvent::Gone {
                display: image.display_id,
                image: image.image,
            }),
            Body::Image(image) => {
                let memory =
                    file.ok_or_else(|| io::Error::other("a picture without its memory"))?;
                shows.show(BufferEvent::Image(image, memory.into()));
            }
            Body::Frame(frame) => shows.show(BufferEvent::Frame(frame)),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsl_windows_protocol::frame_buffer_message as framed;
    use dsl_windows_protocol::types::BufferPlane;
    use std::fs::File;
    use std::io::{Read, Write};
    use std::os::unix::fs::MetadataExt;
    use std::os::unix::net::UnixStream;
    use std::path::PathBuf;
    use std::sync::{mpsc, Mutex};

    struct Screen(Mutex<mpsc::Sender<BufferEvent>>);

    impl Shows for Screen {
        fn show(&self, event: BufferEvent) {
            let _ = self.0.lock().unwrap().send(event);
        }
    }

    fn taking(name: &str) -> (PathBuf, Buffers, mpsc::Receiver<BufferEvent>) {
        let place = std::env::temp_dir().join(format!("dsl-{name}-{}", std::process::id()));
        let (sender, shown) = mpsc::channel();
        let buffers = Buffers::take(&place, Arc::new(Screen(Mutex::new(sender)))).unwrap();
        (place, buffers, shown)
    }

    #[test]
    fn xfr16_a_buffer_link_of_another_definition_is_closed() {
        let (place, buffers, shown) = taking("hello");
        let frame = framed(Body::Frame(WindowFrame::default()));
        let mut old = local_hello("test", "");
        old.schema_hash = vec![1; 32];
        let old = [framed(Body::Hello(old)), frame.clone()].concat();
        for said in [old, frame] {
            let mut guest = UnixStream::connect(&place).unwrap();
            guest.write_all(&said).unwrap();
            // The host closes it, with or without having read all of it.
            assert!(!matches!(guest.read(&mut [0]), Ok(1)));
        }
        drop(buffers);
        assert!(
            shown.try_recv().is_err(),
            "a frame of an unknown peer was shown"
        );
    }

    #[test]
    fn xfr16_a_buffer_comes_with_its_own_memory_and_before_its_frames() {
        let (place, buffers, shown) = taking("buffers");
        let mut guest = UnixStream::connect(&place).unwrap();
        let mut giving = Passing::new(guest.try_clone().unwrap());
        let memory = File::open("/proc/self/exe").unwrap();
        let image = WindowImage {
            display_id: 3,
            image: 8,
            width: 640,
            height: 480,
            planes: vec![BufferPlane::default()],
            ..Default::default()
        };
        let frame = WindowFrame {
            display_id: 3,
            image: 8,
            width: 640,
            height: 480,
            ..Default::default()
        };
        let hello = local_hello("test", "");
        guest.write_all(&framed(Body::Hello(hello))).unwrap();
        // The connection puts the length before it.
        giving
            .send(&framed(Body::Image(image.clone()))[4..], Some(&memory))
            .unwrap();
        // Two messages in pieces that are not theirs.
        let mut rest = framed(Body::Frame(frame));
        rest.extend(framed(Body::Image(WindowImage {
            display_id: 3,
            image: 8,
            ..Default::default()
        })));
        guest.write_all(&rest[..7]).unwrap();
        guest.write_all(&rest[7..]).unwrap();

        match shown.recv().unwrap() {
            BufferEvent::Image(about, descriptor) => {
                assert_eq!(about, image);
                let same = File::from(descriptor).metadata().unwrap();
                assert_eq!(same.ino(), memory.metadata().unwrap().ino());
            }
            other => panic!("{other:?}"),
        }
        assert!(matches!(shown.recv().unwrap(), BufferEvent::Frame(now) if now == frame));
        assert!(matches!(
            shown.recv().unwrap(),
            BufferEvent::Gone {
                display: 3,
                image: 8
            }
        ));
        drop(buffers);
        assert!(!place.exists());
    }
}
