//! What the guest says of its windows, over the way that the kernel's process has to the guest's programs
//! ([`dsw_nt::link`]): the connection as the core knows one, and whoever takes the news. Until there is somebody who shows
//! the windows, they are said here.

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use dsw_nt::link::{Link, Not, LONGEST};
use dsx_base::png::{encode as encode_png, Rgba};
use dsx_guest_windows::types::envelope::Body;
use dsx_guest_windows::types::{LentBuffer, MemoryFrame, MemoryFrameTaken};
use dsx_guest_windows::{checked, decode, encode, host_accept, local_hello};
use dsx_memory::Pool;
use dsx_protocol::control::Rect;
use dsx_transport::{Closer, Connection, FrameSender, TransportError};

/// The most that all buffers say they have together.
const MOST_PICTURES: usize = 512 << 20;

/// The picture of a window as it is now.
#[derive(Default)]
struct Picture {
    width: u32,
    height: u32,
    /// Blue, green, red and how much it covers, line after line.
    points: Vec<u8>,
    /// How many came.
    frames: u64,
}

/// The pictures of the windows, which are read out of the guest's memory where it lends them.
#[derive(Default)]
pub struct Pictures {
    windows: Mutex<HashMap<u32, Picture>>,
}

/// The buffers that one program of the guest's lends.
type Buffers = HashMap<u32, LentBuffer>;

impl Pictures {
    fn windows(&self) -> MutexGuard<'_, HashMap<u32, Picture>> {
        self.windows.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Reads what is new of `frame`, whose buffers are `buffers`, with what fills a line from a place in a buffer. A frame
    /// of a buffer that is not there, or not any more, is left out.
    fn take(
        &self,
        frame: &MemoryFrame,
        buffers: &Buffers,
        mut read: impl FnMut(u32, u64, &mut [u8]) -> Option<()>,
    ) -> Option<()> {
        // DSW's windows are one buffer each.
        let [layer] = &frame.layers[..] else {
            return None;
        };
        let buffer = buffers.get(&layer.image)?;
        let is_whole = (buffer.width, buffer.height) == (frame.width, frame.height);
        is_whole.then_some(())?;
        let mut windows = self.windows();
        let others = windows.iter().filter(|(id, _)| **id != frame.display_id);
        let others: usize = others.map(|(_, one)| one.points.len()).sum();
        let len = frame.width as usize * frame.height as usize * 4;
        (others + len <= MOST_PICTURES).then_some(())?;
        let picture = windows.entry(frame.display_id).or_default();
        let is_new = (picture.width, picture.height) != (frame.width, frame.height);
        if is_new {
            (picture.width, picture.height) = (frame.width, frame.height);
            picture.points = vec![0; len];
        }
        let all = Rect {
            left: 0,
            top: 0,
            right: frame.width as i32,
            bottom: frame.height as i32,
        };
        let part = frame.changed.filter(|_| !is_new).unwrap_or(all);
        let across = |side: i32| side.clamp(0, all.right) as usize;
        let down = |side: i32| side.clamp(0, all.bottom) as usize;
        let (left, right) = (across(part.left), across(part.right));
        let line_len = frame.width as usize * 4;
        for line in down(part.top)..down(part.bottom) {
            let into = &mut picture.points[line * line_len..][left * 4..right * 4];
            let at = u64::from(buffer.stride) * line as u64 + left as u64 * 4;
            read(layer.image, buffer.offset + at, into)?;
        }
        picture.frames += 1;
        Some(())
    }

    /// Says what came, and puts the picture of each window into a file of the folder `into`, if one is named.
    pub fn tell(&self, into: Option<&Path>) {
        let windows = self.windows();
        for (id, picture) in windows.iter() {
            let (width, height, frames) = (picture.width, picture.height, picture.frames);
            println!("the window {id} came {frames} times, now {width} by {height}");
            let Some(into) = into else { continue };
            let points = picture.points.chunks_exact(4);
            let pixels = points.flat_map(|one| [one[2], one[1], one[0], one[3]]);
            let image = Rgba {
                width,
                height,
                pixels: pixels.collect(),
            };
            let path = into.join(format!("window-{id}.png"));
            let written = std::fs::create_dir_all(into)
                .and_then(|()| std::fs::write(&path, encode_png(&image, false)));
            match written {
                Ok(()) => println!("its picture is in {}", path.display()),
                Err(why) => println!("its picture is not in {}: {why}", path.display()),
            }
        }
    }
}

/// How long a program that began has to say who it is.
const HELLO: Duration = Duration::from_secs(10);

/// One program of the guest's, by its number.
pub struct Guest {
    link: Arc<Link>,
    with: u64,
}

impl Guest {
    pub fn new(link: &Arc<Link>, with: u64) -> Guest {
        let link = Arc::clone(link);
        Guest { link, with }
    }
}

fn why(not: Not, len: usize) -> TransportError {
    match not {
        Not::Yet => TransportError::Timeout,
        Not::There => TransportError::Closed,
        Not::Fit => TransportError::FrameTooLarge { len, max: LONGEST },
    }
}

impl Connection for Guest {
    fn send(&mut self, frame: &[u8]) -> Result<(), TransportError> {
        let sent = self.link.send(self.with, frame.to_vec());
        sent.map_err(|not| why(not, frame.len()))
    }

    fn recv(&mut self, timeout: Option<Duration>) -> Result<Vec<u8>, TransportError> {
        let got = self.link.recv(self.with, timeout);
        got.map_err(|not| why(not, 0))
    }

    fn close(&mut self) {
        self.link.close(self.with);
    }

    fn try_clone_sender(&self) -> Option<Box<dyn FrameSender>> {
        Some(Box::new(Says(Guest {
            link: Arc::clone(&self.link),
            with: self.with,
        })))
    }

    fn closer(&self) -> Result<Closer, TransportError> {
        let (link, with) = (Arc::clone(&self.link), self.with);
        Ok(Closer::new(move || link.close(with)))
    }
}

/// Another handle that says something. It ends nothing when it goes.
struct Says(Guest);

impl FrameSender for Says {
    fn send(&mut self, frame: &[u8]) -> Result<(), TransportError> {
        self.0.send(frame)
    }
}

/// Takes the news of every program of the guest's that comes, one after the other, until the guest is over. `hears` gets
/// each that can be, and the pictures of the windows go into `pictures` out of `memory`. News that cannot be end the
/// connection with whoever said them, and the guest may begin again.
fn take(
    link: &Arc<Link>,
    memory: &Pool,
    pictures: &Pictures,
    says: &dyn Fn(&str),
    hears: &mut dyn FnMut(Body),
) {
    let mut last = 0;
    while let Ok(with) = link.accept(last, None) {
        last = with;
        let mut guest = Guest {
            link: Arc::clone(link),
            with,
        };
        let own = local_hello(concat!("dsw-kernel ", env!("CARGO_PKG_VERSION")), "");
        match host_accept(&mut guest, &own, HELLO) {
            Ok(peer) => says(&format!("{} tells of the guest's windows", peer.build)),
            Err(why) => {
                says(&format!("nobody tells of the guest's windows: {why}"));
                guest.close();
                continue;
            }
        }
        let mut buffers = Buffers::new();
        pictures.windows().clear();
        while let Ok(frame) = guest.recv(None) {
            let body = decode(&frame).map_err(|why| why.to_string());
            if let Ok(of @ (Body::LentBuffer(_) | Body::LentBufferGone(_) | Body::MemoryFrame(_))) =
                &body
            {
                let done = checked::picture(of)
                    .and_then(|()| picture(link, memory, pictures, &mut buffers, of));
                match done {
                    Ok(None) => continue,
                    Ok(Some(taken)) => {
                        // One that is gone is heard of by the next that is to come of it.
                        let _ = guest.send(&encode(taken));
                        continue;
                    }
                    Err(why) => {
                        says(&format!("the guest shows what cannot be: {why}"));
                        break;
                    }
                }
            }
            let body = body.and_then(|body| checked::news(&body).map(|()| body));
            match body {
                Ok(body) => {
                    if let Body::WindowRemoved(gone) = &body {
                        pictures.windows().remove(&(gone.task_id as u32));
                    }
                    hears(body);
                }
                Err(why) => {
                    says(&format!("the guest tells of what no window is: {why}"));
                    break;
                }
            }
        }
        guest.close();
    }
}

/// Does what is said of a picture. What the guest is to hear of it.
fn picture(
    link: &Link,
    memory: &Pool,
    pictures: &Pictures,
    buffers: &mut Buffers,
    body: &Body,
) -> Result<Option<Body>, String> {
    match body {
        Body::LentBuffer(told) => {
            // The memory was lent before it was told of. That of a window that closed may be the guest's again already.
            match link.lent_len(told.image) {
                None => return Ok(None),
                Some(len) if len == told.length => {}
                Some(_) => return Err(format!("the buffer {} is not lent so", told.image)),
            }
            buffers.insert(told.image, *told);
            Ok(None)
        }
        Body::LentBufferGone(gone) => {
            buffers.remove(&gone.image);
            Ok(None)
        }
        Body::MemoryFrame(frame) => {
            let read = |image, at, into: &mut [u8]| link.read_lent(memory, image, at, into);
            // One that is not there any more is as well as read: a newer one comes.
            let _ = pictures.take(frame, buffers, read);
            Ok(Some(Body::MemoryFrameTaken(MemoryFrameTaken {
                display_id: frame.display_id,
                frame: frame.frame,
            })))
        }
        _ => Ok(None),
    }
}

/// What `body` says, in words.
pub fn told(body: &Body) -> String {
    match body {
        Body::WindowUpdated(told) => {
            let window = told.window.clone().unwrap_or_default();
            let at = window.bounds.unwrap_or_default();
            format!(
                "the window {} of {} is at {}, {} to {}, {}: {:?}{}",
                window.task_id,
                window.package_name,
                at.left,
                at.top,
                at.right,
                at.bottom,
                window.label,
                if window.focused { ", in front" } else { "" }
            )
        }
        Body::WindowRemoved(gone) => format!("the window {} is gone", gone.task_id),
        Body::WindowCall(asked) => {
            format!("the window {} asks for {:?}", asked.window_id, asked.call)
        }
        Body::WindowOrder(order) => {
            format!("the windows from the front are {:?}", order.window_ids)
        }
        Body::WindowCursor(look) => {
            format!("the pointer over {} is {}", look.window_id, look.shape)
        }
        Body::GuestSays(said) => format!("the guest says: {}", said.what),
        Body::AppDescribed(app) => format!("{} is called {:?}", app.app_id, app.name),
        Body::ProgramOpened(told) if told.error.is_empty() => {
            format!(
                "the program {} runs as {}",
                told.request_id, told.process_id
            )
        }
        Body::ProgramOpened(told) => {
            format!(
                "the program {} does not run: {}",
                told.request_id, told.error
            )
        }
        Body::ProgramEnded(told) => {
            format!(
                "the program {} ended with {:#x}",
                told.request_id, told.code
            )
        }
        _ => "something else".to_owned(),
    }
}

/// Takes the news of the guest of `link`, whose memory is `memory`, and says them, until the guest is over.
pub fn hear(link: &Arc<Link>, memory: &Pool, pictures: &Pictures) {
    let says = |what: &str| println!("the windows: {what}");
    take(link, memory, pictures, &says, &mut |body| {
        says(&told(&body))
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsw_nt::link;
    use dsx_guest_windows::guest_connect;
    use dsx_guest_windows::types::{MemoryLayer, WindowOrder};
    use dsx_memory::PAGE;
    use std::sync::mpsc::{channel, Receiver};

    /// The guest's end, as the driver has it: by the same requests, out of a guest's memory.
    struct Driver<'a> {
        link: &'a Link,
        memory: Pool,
        /// Gets one whenever the line is raised.
        raised: &'a Mutex<Receiver<()>>,
    }

    /// Ends the link however the test ends, so that whoever waits for a program does too.
    struct Ends<'a>(&'a Link);

    impl Drop for Ends<'_> {
        fn drop(&mut self) {
            self.0.over();
        }
    }

    /// A page whose tables are itself, so that the first pages are at their own places.
    const TABLES: u64 = 0x1000;
    const MESSAGE: u64 = 0x10_0000;

    impl<'a> Driver<'a> {
        fn new(link: &'a Link, raised: &'a Mutex<Receiver<()>>) -> Self {
            let memory = Pool::create(4 << 20).unwrap();
            memory.commit(0, 2 << 20).unwrap();
            // Three tables of one entry, and one large page behind them.
            for (at, entry) in [(0, TABLES + PAGE), (PAGE, TABLES + 2 * PAGE)] {
                memory
                    .write(TABLES + at, &(entry | 3).to_le_bytes())
                    .unwrap();
            }
            let large: u64 = 1 << 7 | 3;
            memory
                .write(TABLES + 2 * PAGE, &large.to_le_bytes())
                .unwrap();
            Driver {
                link,
                memory,
                raised,
            }
        }

        fn asks(&self, what: u64, len: usize) -> u32 {
            let given = [what, 0, len as u64, MESSAGE];
            link::answer(self.link, &self.memory, TABLES, given).0
        }

        fn says(&self, message: &[u8]) -> u32 {
            self.memory.write(MESSAGE, message).unwrap();
            self.asks(1, message.len())
        }
    }

    impl Connection for Driver<'_> {
        fn send(&mut self, frame: &[u8]) -> Result<(), TransportError> {
            match self.says(frame) {
                0 => Ok(()),
                _ => Err(TransportError::Closed),
            }
        }

        fn recv(&mut self, _: Option<Duration>) -> Result<Vec<u8>, TransportError> {
            loop {
                match self.asks(2, LONGEST) {
                    0 => {
                        let raised = self.raised.lock().unwrap();
                        raised.recv().map_err(|_| TransportError::Closed)?
                    }
                    len if len as usize <= LONGEST => {
                        let mut message = vec![0; len as usize];
                        self.memory.read(MESSAGE, &mut message).unwrap();
                        return Ok(message);
                    }
                    _ => return Err(TransportError::Closed),
                }
            }
        }

        fn close(&mut self) {}

        fn closer(&self) -> Result<Closer, TransportError> {
            Err(TransportError::Closed)
        }
    }

    #[test]
    fn w_fr5_news_of_windows_come_out_of_the_guest_and_a_wrong_one_ends_only_its_connection() {
        let link = Arc::new(Link::default());
        let (raises, raised) = channel();
        let raised = Mutex::new(raised);
        link.begins(Box::new(move || {
            raises.send(()).map_err(std::io::Error::other)
        }));
        let (said, heard) = (Mutex::new(Vec::new()), Mutex::new(Vec::new()));
        std::thread::scope(|threads| {
            let _ends = Ends(&link);
            let host = Arc::clone(&link);
            let (said, heard) = (&said, &heard);
            threads.spawn(move || {
                let says = |what: &str| said.lock().unwrap().push(what.to_owned());
                let none = Pool::create(1 << 20).unwrap();
                let pictures = Pictures::default();
                take(&host, &none, &pictures, &says, &mut |body| {
                    heard.lock().unwrap().push(body)
                });
            });
            let order = |all: &[i32]| {
                encode(Body::WindowOrder(WindowOrder {
                    window_ids: all.to_vec(),
                }))
            };
            // Each wrong one is behind a good one, and the next program is heard again.
            for wrong in [order(&[1, 1]), vec![0xFF; 9]] {
                let mut guest = Driver::new(&link, &raised);
                assert_eq!(guest.asks(0, 0), 0);
                let own = local_hello("an agent", "");
                guest_connect(&mut guest, &own, HELLO).unwrap();
                guest.send(&order(&[2, 1])).unwrap();
                guest.send(&wrong).unwrap();
                assert_eq!(guest.recv(None), Err(TransportError::Closed));
            }
        });
        assert_eq!(heard.lock().unwrap().len(), 2);
        let said = said.lock().unwrap();
        assert_eq!(said.len(), 4, "{said:?}");
        assert!(said[1].contains("twice"), "{said:?}");
    }

    #[test]
    fn w_fr5_a_picture_is_read_where_it_is_new_and_only_out_of_a_buffer_that_is_lent() {
        let buffer = LentBuffer {
            image: 3,
            length: 4096,
            offset: 8,
            stride: 20,
            width: 4,
            height: 3,
            ..LentBuffer::default()
        };
        let buffers = Buffers::from([(3, buffer)]);
        let frame = |image, changed| MemoryFrame {
            display_id: 7,
            frame: 1,
            width: 4,
            height: 3,
            layers: vec![MemoryLayer {
                image,
                ..MemoryLayer::default()
            }],
            changed,
        };
        let pictures = Pictures::default();
        let asked = Mutex::new(Vec::new());
        let read = |byte| {
            let asked = &asked;
            move |image: u32, at: u64, into: &mut [u8]| {
                asked.lock().unwrap().push((image, at, into.len()));
                into.fill(byte);
                Some(())
            }
        };
        let part = Some(Rect {
            left: 1,
            top: 1,
            right: 3,
            bottom: 2,
        });
        // The first one is all new, whatever it says.
        pictures.take(&frame(3, part), &buffers, read(1)).unwrap();
        let told = std::mem::take(&mut *asked.lock().unwrap());
        assert_eq!(told, [(3, 8, 16), (3, 28, 16), (3, 48, 16)]);
        pictures.take(&frame(3, part), &buffers, read(2)).unwrap();
        assert_eq!(*asked.lock().unwrap(), [(3, 32, 8)]);
        let points = pictures.windows()[&7].points.clone();
        assert_eq!(
            points[16..32],
            [1, 1, 1, 1, 2, 2, 2, 2, 2, 2, 2, 2, 1, 1, 1, 1]
        );
        // Parts that are outside are cut off, and a buffer that is not lent is none.
        let outside = Some(Rect {
            left: -9,
            top: 2,
            right: 99,
            bottom: 99,
        });
        asked.lock().unwrap().clear();
        pictures
            .take(&frame(3, outside), &buffers, read(3))
            .unwrap();
        assert_eq!(*asked.lock().unwrap(), [(3, 48, 16)]);
        assert!(pictures.take(&frame(4, None), &buffers, read(4)).is_none());
        assert!(pictures
            .take(&frame(3, None), &buffers, |_, _, _| None)
            .is_none());
        assert_eq!(pictures.windows()[&7].frames, 3);
    }
}
