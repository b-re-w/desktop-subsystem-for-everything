//! The GPU buffers of the guests' windows. On a Linux host an app draws on the GPU itself, so
//! its buffers are the host's: the kernel hands each one's descriptor over with the message that
//! describes it, and the desktop shows them as they are.

use std::collections::{BTreeSet, VecDeque};
use std::fs::Permissions;
use std::io;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use dsl_windows_protocol::types::{buffer_message::Body, WindowFrame, WindowImage};
use dsl_windows_protocol::{check, decode_buffer_message, local_hello, LONGEST_BUFFER_MESSAGE};

/// The most descriptors one read takes.
const MOST: usize = 16;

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

/// Whether the desktop makes a buffer of this image: it shows `formats`, and an image has at most
/// four planes, each within the memory.
pub fn check_image(
    about: &WindowImage,
    memory: &OwnedFd,
    formats: &BTreeSet<(u32, u64)>,
) -> Result<(), String> {
    let format = (about.fourcc, about.modifier);
    if !formats.contains(&format) {
        return Err(format!("the desktop does not show the format {format:x?}"));
    }
    let sides = [about.width, about.height];
    if sides
        .iter()
        .any(|side| *side == 0 || *side > i32::MAX as u32)
    {
        return Err(format!("{sides:?} is no size"));
    }
    if about.planes.len() > 4 {
        return Err(format!("it has {} planes", about.planes.len()));
    }
    // SAFETY: a plain call on a descriptor of this process's.
    let length = unsafe { libc::lseek(memory.as_raw_fd(), 0, libc::SEEK_END) };
    let Ok(length) = u64::try_from(length) else {
        // Not every driver says how long a buffer is, and the desktop asks the same way.
        return Ok(());
    };
    for (at, plane) in about.planes.iter().enumerate() {
        // Only the first plane surely has a row for each of the image's.
        let rows = if at == 0 { about.height } else { 1 };
        let end = u64::from(plane.offset) + u64::from(plane.stride) * u64::from(rows);
        if plane.stride == 0 || end > length {
            return Err(format!("its plane {at} is not within its memory"));
        }
    }
    Ok(())
}

fn read(stream: &UnixStream, shows: &dyn Shows) -> io::Result<()> {
    let mut descriptors = VecDeque::new();
    let mut waiting: Vec<u8> = Vec::new();
    let mut piece = [0u8; LONGEST_BUFFER_MESSAGE];
    let mut greeted = false;
    loop {
        let length = receive(stream, &mut piece, &mut descriptors)?;
        if length == 0 {
            return Ok(());
        }
        waiting.extend_from_slice(&piece[..length]);
        let mut at = 0;
        while let Some(head) = waiting.get(at..at + 4) {
            let size = u32::from_le_bytes([head[0], head[1], head[2], head[3]]) as usize;
            if size > LONGEST_BUFFER_MESSAGE {
                return Err(io::Error::other("a message longer than any there is"));
            }
            let Some(message) = waiting.get(at + 4..at + 4 + size) else {
                break;
            };
            at += 4 + size;
            let body = decode_buffer_message(message)
                .map_err(|error| io::Error::other(error.to_string()))?;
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
                    let descriptor = descriptors
                        .pop_front()
                        .ok_or_else(|| io::Error::other("a picture without its memory"))?;
                    shows.show(BufferEvent::Image(image, descriptor));
                }
                Body::Frame(frame) => shows.show(BufferEvent::Frame(frame)),
            }
        }
        waiting.drain(..at);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsl_windows_protocol::frame_buffer_message as framed;
    use dsl_windows_protocol::types::BufferPlane;
    use std::io::{Read, Write};
    use std::sync::{mpsc, Mutex};

    struct Screen(Mutex<mpsc::Sender<BufferEvent>>);

    impl Shows for Screen {
        fn show(&self, event: BufferEvent) {
            let _ = self.0.lock().unwrap().send(event);
        }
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
    fn xfr16_only_a_buffer_the_desktop_shows_reaches_it() {
        let place = std::env::temp_dir().join(format!("dsl-memory-{}", std::process::id()));
        let file = std::fs::File::create(&place).unwrap();
        std::fs::remove_file(&place).unwrap();
        file.set_len(4 * 64 * 32).unwrap();
        let memory = OwnedFd::from(file);
        let formats = BTreeSet::from([(1, 7)]);
        let plane = BufferPlane {
            offset: 0,
            stride: 4 * 64,
        };
        let good = WindowImage {
            width: 64,
            height: 32,
            fourcc: 1,
            modifier: 7,
            planes: vec![plane],
            ..Default::default()
        };
        assert_eq!(check_image(&good, &memory, &formats), Ok(()));
        let refused = |change: &dyn Fn(&mut WindowImage)| {
            let mut image = good.clone();
            change(&mut image);
            check_image(&image, &memory, &formats).is_err()
        };
        assert!(refused(&|image| image.modifier = 8), "another modifier");
        assert!(refused(&|image| image.fourcc = 2), "another format");
        assert!(refused(&|image| image.width = 0), "no size");
        assert!(refused(&|image| image.height = 33), "more rows than it has");
        assert!(
            refused(&|image| image.planes = vec![plane; 5]),
            "five planes"
        );
        assert!(
            refused(&|image| image.planes.push(BufferPlane {
                offset: 4 * 64 * 32,
                stride: 1
            })),
            "a second plane after the end"
        );
    }

    #[test]
    fn xfr16_a_buffer_link_of_another_definition_is_closed() {
        let place = std::env::temp_dir().join(format!("dsl-hello-{}", std::process::id()));
        let buffers = Buffers::bind(&place).unwrap();
        let (sender, shown) = mpsc::channel();
        buffers.serve(Arc::new(Screen(Mutex::new(sender)))).unwrap();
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
        let place = std::env::temp_dir().join(format!("dsl-buffers-{}", std::process::id()));
        let buffers = Buffers::bind(&place).unwrap();
        let (sender, shown) = mpsc::channel();
        buffers.serve(Arc::new(Screen(Mutex::new(sender)))).unwrap();
        let mut guest = UnixStream::connect(&place).unwrap();
        let memory = std::fs::File::open("/proc/self/exe").unwrap();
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
        send_with(
            &guest,
            &framed(Body::Image(image.clone())),
            memory.as_raw_fd(),
        );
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
