//! The GPU buffers of the guests' windows. On a Linux host an app draws on the GPU itself, so
//! its buffers are the host's: the kernel hands each one's descriptor over with the message that
//! describes it, and the desktop shows them as they are.

use std::collections::VecDeque;
use std::fs::Permissions;
use std::io;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use dsx_protocol::renderer::decode_body;
use dsx_protocol::renderer::types::{envelope::Body, GpuFrame, GpuImage};

/// The name the guest reaches this by: `/dev/host-dsl-buffers`.
pub const LINK: &str = "dsl-buffers";

/// The longest message: these are a few numbers each.
const LONGEST: usize = 4096;

/// The most descriptors one read takes.
const MOST: usize = 16;

#[derive(Debug)]
pub enum BufferEvent {
    /// An image a window's frames will be in.
    Image(GpuImage, OwnedFd),
    /// No frame will be in this image again.
    Gone {
        display: u32,
        image: u32,
    },
    Frame(GpuFrame),
}

pub trait Shows: Send + Sync + 'static {
    fn show(&self, event: BufferEvent);
}

/// Where the guests' compositors hand their buffers in. The socket goes with it.
pub struct Buffers {
    listener: Arc<UnixListener>,
    place: PathBuf,
}

impl Buffers {
    pub fn bind(place: &Path) -> io::Result<Buffers> {
        // The service has this state for itself, so what is there was left by one that ended.
        match std::fs::remove_file(place) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
            _ => {}
        }
        let listener = Arc::new(UnixListener::bind(place)?);
        std::fs::set_permissions(place, Permissions::from_mode(0o600))?;
        Ok(Buffers {
            listener,
            place: place.to_owned(),
        })
    }

    /// Takes the buffers of every compositor that connects, until this is dropped.
    pub fn serve(&self, shows: Arc<dyn Shows>) -> io::Result<()> {
        let listener = Arc::clone(&self.listener);
        std::thread::Builder::new()
            .name("dsl-buffers".into())
            .spawn(move || {
                while let Ok((stream, _)) = listener.accept() {
                    let shows = Arc::clone(&shows);
                    let started = std::thread::Builder::new()
                        .name("dsl-buffers-guest".into())
                        .spawn(move || {
                            if let Err(error) = read(&stream, &*shows) {
                                eprintln!("dsl-hostd: a distribution's pictures end: {error}");
                            }
                        });
                    if let Err(error) = started {
                        eprintln!("dsl-hostd: a distribution's pictures are not taken: {error}");
                    }
                }
            })
            .map(drop)
    }
}

impl Drop for Buffers {
    fn drop(&mut self) {
        // SAFETY: a plain call on an open socket; the accept that waits on it returns.
        unsafe { libc::shutdown(self.listener.as_raw_fd(), libc::SHUT_RDWR) };
        let _ = std::fs::remove_file(&self.place);
    }
}

/// Reads bytes and the descriptors that came with them.
fn receive(
    stream: &UnixStream,
    bytes: &mut [u8],
    descriptors: &mut VecDeque<OwnedFd>,
) -> io::Result<usize> {
    // SAFETY: the size of a control message of so many descriptors.
    let room = unsafe { libc::CMSG_SPACE((MOST * size_of::<RawFd>()) as u32) } as usize;
    // Eight bytes at a time, so that it is aligned as a control message's header is.
    let mut control = vec![0u64; room.div_ceil(8)];
    let mut part = libc::iovec {
        iov_base: bytes.as_mut_ptr().cast(),
        iov_len: bytes.len(),
    };
    // SAFETY: plain data; every field the call reads is set below.
    let mut message: libc::msghdr = unsafe { std::mem::zeroed() };
    message.msg_iov = &mut part;
    message.msg_iovlen = 1;
    message.msg_control = control.as_mut_ptr().cast();
    message.msg_controllen = room as _;
    let length = loop {
        // SAFETY: the message names buffers that outlive the call, with their lengths.
        let length =
            unsafe { libc::recvmsg(stream.as_raw_fd(), &mut message, libc::MSG_CMSG_CLOEXEC) };
        if length >= 0 {
            break length as usize;
        }
        let error = io::Error::last_os_error();
        if error.kind() != io::ErrorKind::Interrupted {
            return Err(error);
        }
    };
    // SAFETY: walks the control messages the kernel wrote into `control`; each descriptor in
    // them is new and nobody else's.
    unsafe {
        let mut header = libc::CMSG_FIRSTHDR(&message);
        while !header.is_null() {
            let about = &*header;
            if about.cmsg_level == libc::SOL_SOCKET && about.cmsg_type == libc::SCM_RIGHTS {
                let data = libc::CMSG_DATA(header);
                let size = about.cmsg_len as usize - (data as usize - header as usize);
                for at in 0..size / size_of::<RawFd>() {
                    let raw = data.cast::<RawFd>().add(at).read_unaligned();
                    descriptors.push_back(OwnedFd::from_raw_fd(raw));
                }
            }
            header = libc::CMSG_NXTHDR(&message, header);
        }
    }
    if message.msg_flags & libc::MSG_CTRUNC != 0 {
        return Err(io::Error::other("descriptors were lost on the way"));
    }
    Ok(length)
}

fn read(stream: &UnixStream, shows: &dyn Shows) -> io::Result<()> {
    let mut descriptors = VecDeque::new();
    let mut waiting: Vec<u8> = Vec::new();
    let mut piece = [0u8; LONGEST];
    loop {
        let length = receive(stream, &mut piece, &mut descriptors)?;
        if length == 0 {
            return Ok(());
        }
        waiting.extend_from_slice(&piece[..length]);
        let mut at = 0;
        while let Some(head) = waiting.get(at..at + 4) {
            let size = u32::from_le_bytes([head[0], head[1], head[2], head[3]]) as usize;
            if size > LONGEST {
                return Err(io::Error::other("a message longer than any there is"));
            }
            let Some(message) = waiting.get(at + 4..at + 4 + size) else {
                break;
            };
            at += 4 + size;
            match decode_body(message).map_err(|error| io::Error::other(error.to_string()))? {
                Body::GpuImage(image) if image.width == 0 || image.height == 0 => {
                    shows.show(BufferEvent::Gone {
                        display: image.display_id,
                        image: image.slot,
                    })
                }
                Body::GpuImage(image) => {
                    let descriptor = descriptors
                        .pop_front()
                        .ok_or_else(|| io::Error::other("a picture without its memory"))?;
                    shows.show(BufferEvent::Image(image, descriptor));
                }
                Body::GpuFrame(frame) => shows.show(BufferEvent::Frame(frame)),
                // Nothing else is said here.
                _ => return Err(io::Error::other("a message that is no picture's")),
            }
        }
        waiting.drain(..at);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsx_protocol::renderer::encode_body;
    use std::io::Write;
    use std::sync::{mpsc, Mutex};

    struct Screen(Mutex<mpsc::Sender<BufferEvent>>);

    impl Shows for Screen {
        fn show(&self, event: BufferEvent) {
            let _ = self.0.lock().unwrap().send(event);
        }
    }

    fn framed(body: Body) -> Vec<u8> {
        let message = encode_body(body);
        let mut framed = (message.len() as u32).to_le_bytes().to_vec();
        framed.extend_from_slice(&message);
        framed
    }

    fn send_with(stream: &UnixStream, bytes: &[u8], descriptor: RawFd) {
        // SAFETY: as in `receive`, for one descriptor.
        unsafe {
            let mut control = [0u64; 8];
            let mut part = libc::iovec {
                iov_base: bytes.as_ptr().cast_mut().cast(),
                iov_len: bytes.len(),
            };
            let mut message: libc::msghdr = std::mem::zeroed();
            message.msg_iov = &mut part;
            message.msg_iovlen = 1;
            message.msg_control = control.as_mut_ptr().cast();
            message.msg_controllen = libc::CMSG_SPACE(4) as _;
            let header = libc::CMSG_FIRSTHDR(&message);
            (*header).cmsg_level = libc::SOL_SOCKET;
            (*header).cmsg_type = libc::SCM_RIGHTS;
            (*header).cmsg_len = libc::CMSG_LEN(4) as _;
            libc::CMSG_DATA(header)
                .cast::<RawFd>()
                .write_unaligned(descriptor);
            assert_eq!(
                libc::sendmsg(stream.as_raw_fd(), &message, 0),
                bytes.len() as isize
            );
        }
    }

    #[test]
    fn xfr16_a_buffer_comes_with_its_own_memory_and_before_its_frames() {
        let place = std::env::temp_dir().join(format!("dsl-buffers-{}", std::process::id()));
        let buffers = Buffers::bind(&place).unwrap();
        let (sender, shown) = mpsc::channel();
        buffers.serve(Arc::new(Screen(Mutex::new(sender)))).unwrap();
        let mut guest = UnixStream::connect(&place).unwrap();
        let memory = std::fs::File::open("/proc/self/exe").unwrap();
        let image = GpuImage {
            display_id: 3,
            slot: 8,
            width: 640,
            height: 480,
            ..Default::default()
        };
        let frame = GpuFrame {
            display_id: 3,
            slot: 8,
            width: 640,
            height: 480,
            ..Default::default()
        };
        send_with(
            &guest,
            &framed(Body::GpuImage(image.clone())),
            memory.as_raw_fd(),
        );
        // Two messages in pieces that are not theirs.
        let mut rest = framed(Body::GpuFrame(frame.clone()));
        rest.extend(framed(Body::GpuImage(GpuImage {
            display_id: 3,
            slot: 8,
            ..Default::default()
        })));
        guest.write_all(&rest[..7]).unwrap();
        guest.write_all(&rest[7..]).unwrap();

        match shown.recv().unwrap() {
            BufferEvent::Image(about, descriptor) => {
                assert_eq!(about, image);
                use std::os::unix::fs::MetadataExt;
                let same = std::fs::File::from(descriptor).metadata().unwrap();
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
