//! The pictures of the windows that the agent tells of. Each has memory of its own that goes to the host, which reads it
//! there. A new picture is put there only once the host has read the last one, and until then Windows keeps what is new:
//! nothing is drawn or copied that nobody would see.
//!
//! Where Windows captures no windows, it prints them ([`dsw_guest_windows::printed`]). The host says that it has read a printed picture
//! only once it sees something new where the window is, and that is when the next one is printed.

use std::collections::{HashMap, HashSet};
use std::io;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::ptr::null;

use dsw_guest_picture::{has_processor, Capture, Drawer, Picture};
use dsw_guest_windows::frame::{differs, PRINTED};
use dsw_guest_windows::printed::{Image, Printer, Prints};
use dsw_guest_windows::seen::Handle;
use dsx_guest_windows::types::envelope::Body;
use dsx_guest_windows::types::{GuestSays, LentBuffer, LentBufferGone, MemoryFrame, MemoryLayer};
use dsx_protocol::control::Rect;
use windows::Win32::Foundation::HWND;
use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
use windows_sys::Win32::System::Memory::{
    CreateFileMappingW, MapViewOfFile, UnmapViewOfFile, FILE_MAP_WRITE, MEMORY_MAPPED_VIEW_ADDRESS,
    PAGE_READWRITE,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{GetWindowLongPtrW, GWL_STYLE, WS_CAPTION};

const PAGE: usize = 4096;
/// Blue, green, red and how much it covers, as the names of such forms go.
const FORM: u32 = u32::from_le_bytes(*b"AR24");

/// Memory for the picture of one window.
struct Buffer {
    /// Its number for the host.
    image: u32,
    size: (u32, u32),
    section: OwnedHandle,
    at: *mut u8,
    len: usize,
}

impl Buffer {
    fn new(image: u32, (width, height): (u32, u32)) -> io::Result<Buffer> {
        let len = (width as usize * height as usize * 4).next_multiple_of(PAGE);
        // SAFETY: memory without a name, and nothing else is given.
        unsafe {
            let high = (len as u64 >> 32) as u32;
            let made = CreateFileMappingW(
                INVALID_HANDLE_VALUE,
                null(),
                PAGE_READWRITE,
                high,
                len as u32,
                null(),
            );
            if made.is_null() {
                return Err(io::Error::last_os_error());
            }
            let section = OwnedHandle::from_raw_handle(made);
            let at = MapViewOfFile(made, FILE_MAP_WRITE, 0, 0, len);
            if at.Value.is_null() {
                return Err(io::Error::last_os_error());
            }
            Ok(Buffer {
                image,
                size: (width, height),
                section,
                at: at.Value.cast(),
                len,
            })
        }
    }

    fn told(&self) -> Body {
        let (width, height) = self.size;
        Body::LentBuffer(LentBuffer {
            image: self.image,
            // The service takes the memory out of this process by it.
            address: self.section.as_raw_handle() as u64,
            length: self.len as u64,
            stride: width * 4,
            width,
            height,
            fourcc: FORM,
            ..LentBuffer::default()
        })
    }

    /// Puts what is new of `picture` here, which has the same size.
    fn put(&mut self, picture: &Picture<'_>, is_all: bool) {
        let all = [windows::Win32::Foundation::RECT {
            left: 0,
            top: 0,
            right: self.size.0 as i32,
            bottom: self.size.1 as i32,
        }];
        let stride = self.size.0 as usize * 4;
        for part in if is_all { &all[..] } else { picture.new } {
            let [left, top, right, bottom] =
                [part.left, part.top, part.right, part.bottom].map(|side| side as usize);
            for line in top..bottom {
                let from = &picture.bytes[line * picture.pitch..][left * 4..right * 4];
                // SAFETY: the parts are inside of the picture, which is as large as this. The host reads here only after it
                // is told to, and this process writes only after the host has read.
                unsafe {
                    let into = self.at.add(line * stride + left * 4);
                    into.copy_from_nonoverlapping(from.as_ptr(), from.len());
                }
            }
        }
    }
}

/// Whether the window has a title bar. Those without, such as menus, Windows captures never.
fn has_title(handle: Handle) -> bool {
    // SAFETY: only a question about a window, which may be gone.
    let style = unsafe { GetWindowLongPtrW(handle as _, GWL_STYLE) } as u32;
    style & WS_CAPTION == WS_CAPTION
}

impl Drop for Buffer {
    fn drop(&mut self) {
        // SAFETY: the view that was made for this one.
        unsafe {
            UnmapViewOfFile(MEMORY_MAPPED_VIEW_ADDRESS {
                Value: self.at.cast(),
            })
        };
    }
}

/// Where the pictures of a window come from.
enum Source {
    Captured(Capture),
    /// With the last one, by which what is new of the next is found.
    Printed(Prints, Vec<u8>),
}

struct Shown {
    id: i32,
    source: Source,
    buffer: Option<Buffer>,
    /// How many frames were told of.
    frame: u64,
    /// The host reads the last one still, and there is a newer one.
    is_read: bool,
    is_newer: bool,
    /// The host wants all of it again.
    is_all: bool,
}

/// The pictures of all windows. `heard` has to have the thread that has this come to [`Pictures::newer`].
pub struct Pictures<F> {
    heard: F,
    drawer: Option<Drawer>,
    printer: Option<Printer>,
    /// Whether Windows captures windows here. Nobody knows before the first.
    captures: Option<bool>,
    shown: HashMap<Handle, Shown>,
    last_image: u32,
    /// Why there are none was told of already.
    told_why: bool,
    /// They broke off for the first time, and are to begin anew.
    is_to_begin: bool,
    /// Windows captures none of these, such as menus. The host has them from the screen then.
    without: HashSet<Handle>,
    /// They broke off before.
    has_broken: bool,
}

impl<F: Fn(Handle) + Clone + Send + 'static> Pictures<F> {
    pub fn new(heard: F) -> Self {
        Pictures {
            heard,
            drawer: None,
            printer: None,
            captures: None,
            shown: HashMap::new(),
            last_image: 0,
            told_why: false,
            is_to_begin: false,
            without: HashSet::new(),
            has_broken: false,
        }
    }

    fn why(&mut self, what: &str, news: &mut Vec<Body>) {
        if !std::mem::replace(&mut self.told_why, true) {
            let what = what.replace(char::is_control, " ");
            news.push(Body::GuestSays(GuestSays { what }));
        }
    }

    /// Whether [`Pictures::of`] is to be called again, though no window changed. Once: what breaks off each time is tried
    /// again only when a window does.
    pub fn is_to_begin(&mut self) -> bool {
        std::mem::take(&mut self.is_to_begin)
    }

    /// These windows have pictures from now on, each with its number, and no others.
    pub fn of(&mut self, windows: HashMap<Handle, i32>) -> Vec<Body> {
        let mut news = Vec::new();
        self.shown.retain(|handle, shown| {
            let stays = windows.get(handle) == Some(&shown.id);
            if !stays {
                news.extend(shown.buffer.take().map(|buffer| gone(&buffer)));
            }
            stays
        });
        self.without.retain(|handle| windows.contains_key(handle));
        for (handle, id) in windows {
            if let Some(shown) = self.shown.get(&handle) {
                // There was nothing to print yet.
                if let (Source::Printed(prints, _), None, Some(printer)) =
                    (&shown.source, &shown.buffer, &self.printer)
                {
                    printer.ask(prints);
                }
                continue;
            }
            if self.without.contains(&handle) {
                continue;
            }
            match self.source(handle) {
                Ok(source) => {
                    let shown = Shown {
                        id,
                        source,
                        buffer: None,
                        frame: 0,
                        is_read: false,
                        is_newer: false,
                        is_all: false,
                    };
                    self.shown.insert(handle, shown);
                }
                Err(why) => {
                    self.without.insert(handle);
                    self.why(&format!("a window has no picture: {why}"), &mut news);
                }
            }
        }
        if self.shown.is_empty() {
            // Nothing that draws is kept for no window.
            (self.drawer, self.printer) = (None, None);
        }
        news
    }

    /// What has the pictures of a window.
    fn source(&mut self, handle: Handle) -> Result<Source, String> {
        let captures = *self.captures.get_or_insert_with(has_processor);
        let why = match captures {
            true => match self.begin(handle) {
                Ok(capture) => return Ok(Source::Captured(capture)),
                Err(why) => why.to_string(),
            },
            false => "Windows captures none here".to_owned(),
        };
        if !has_title(handle) {
            return Err(why);
        }
        // What refuses one window of an app refuses them all, and its service ends each time.
        self.captures = Some(false);
        if self.printer.is_none() {
            let printer = Printer::new(self.heard.clone()).map_err(|why| why.to_string())?;
            self.printer = Some(printer);
        }
        let printer = self.printer.as_ref().ok_or(why)?;
        let prints = printer.of(handle);
        printer.ask(&prints);
        Ok(Source::Printed(prints, Vec::new()))
    }

    fn begin(&mut self, handle: Handle) -> windows::core::Result<Capture> {
        if self.drawer.is_none() {
            self.drawer = Some(Drawer::new(false)?);
        }
        let Some(drawer) = &self.drawer else {
            return Err(windows::core::Error::empty());
        };
        let heard = self.heard.clone();
        Capture::begin(drawer, HWND(handle as *mut _), move || heard(handle))
    }

    /// There is a newer picture of the window.
    pub fn newer(&mut self, handle: Handle) -> Vec<Body> {
        let mut news = Vec::new();
        let Some(shown) = self.shown.get_mut(&handle) else {
            return news;
        };
        if let Source::Printed(prints, last) = &mut shown.source {
            let Some(image) = prints.take() else {
                return news;
            };
            let what = (&mut shown.buffer, &mut self.last_image, last);
            match put_printed(image, what, std::mem::take(&mut shown.is_all)) {
                Ok(None) => {}
                Ok(Some((gone_or_lent, mut frame))) => {
                    news.extend(gone_or_lent);
                    shown.frame += 1;
                    frame.display_id = shown.id as u32;
                    frame.frame = shown.frame;
                    news.push(Body::MemoryFrame(frame));
                }
                Err(why) => self.why(&format!("no memory for a picture: {why}"), &mut news),
            }
            return news;
        }
        let (Source::Captured(capture), Some(drawer)) = (&mut shown.source, &self.drawer) else {
            return news;
        };
        if shown.is_read {
            shown.is_newer = true;
            return news;
        }
        let last_image = &mut self.last_image;
        let (buffer, is_all) = (&mut shown.buffer, std::mem::take(&mut shown.is_all));
        let mut put = Ok(None);
        let taken = capture.take(drawer, |picture| {
            let size = (picture.width, picture.height);
            let mut is_all = is_all;
            if buffer.as_ref().is_none_or(|buffer| buffer.size != size) {
                news.extend(buffer.take().map(|buffer| gone(&buffer)));
                *last_image += 1;
                match Buffer::new(*last_image, size) {
                    Ok(made) => news.push(buffer.insert(made).told()),
                    Err(why) => {
                        put = Err(why.to_string());
                        return;
                    }
                }
                is_all = true;
            }
            let Some(buffer) = buffer else { return };
            buffer.put(picture, is_all);
            let whole = Rect {
                right: size.0 as i32,
                bottom: size.1 as i32,
                ..Rect::default()
            };
            let mut new = picture.new.iter().map(|one| Rect {
                left: one.left,
                top: one.top,
                right: one.right,
                bottom: one.bottom,
            });
            let first = new.next().unwrap_or_default();
            let new = new.fold(first, |all, one| Rect {
                left: all.left.min(one.left),
                top: all.top.min(one.top),
                right: all.right.max(one.right),
                bottom: all.bottom.max(one.bottom),
            });
            put = Ok(Some((buffer.image, size, whole, (!is_all).then_some(new))));
        });
        match (taken, put) {
            (Ok(_), Ok(Some((image, (width, height), whole, changed)))) => {
                shown.frame += 1;
                shown.is_read = true;
                news.push(Body::MemoryFrame(MemoryFrame {
                    display_id: shown.id as u32,
                    frame: shown.frame,
                    width,
                    height,
                    layers: vec![MemoryLayer {
                        image,
                        right: width as f32,
                        bottom: height as f32,
                        place: Some(whole),
                        surface: 1,
                        changed: Some(changed.unwrap_or(whole)),
                        ..MemoryLayer::default()
                    }],
                    changed,
                }));
            }
            (Ok(_), Ok(None)) => {}
            (Ok(_), Err(why)) => self.why(&format!("no memory for a picture: {why}"), &mut news),
            (Err(why), _) => {
                // What draws is another one from here on, as after the display was set up anew.
                let shown = std::mem::take(&mut self.shown);
                let (broken, printed): (HashMap<_, _>, HashMap<_, _>) = shown
                    .into_iter()
                    .partition(|(_, one)| matches!(one.source, Source::Captured(_)));
                self.shown = printed;
                let buffers = broken.into_values().filter_map(|shown| shown.buffer);
                news.extend(buffers.map(|buffer| gone(&buffer)));
                self.drawer = None;
                self.is_to_begin = !std::mem::replace(&mut self.has_broken, true);
                self.why(&format!("a picture broke off: {why}"), &mut news);
            }
        }
        news
    }

    /// The host has read the last picture of the window of this number.
    pub fn read(&mut self, id: i32) -> Vec<Body> {
        self.again(id, false)
    }

    /// The host wants all of the window of this number.
    pub fn wanted(&mut self, id: i32) -> Vec<Body> {
        self.again(id, true)
    }

    fn again(&mut self, id: i32, is_all: bool) -> Vec<Body> {
        let mut all = self.shown.iter_mut();
        let Some((handle, shown)) = all.find(|(_, shown)| shown.id == id) else {
            return Vec::new();
        };
        let handle = *handle;
        shown.is_read = false;
        if let Source::Printed(prints, _) = &shown.source {
            shown.is_all |= is_all;
            if let Some(printer) = &self.printer {
                printer.ask(prints);
            }
            return Vec::new();
        }
        if is_all {
            // What the host had is gone with its memory, and Windows gives a picture only when something is new. A capture
            // that begins anew gives all.
            let mut news: Vec<Body> = shown
                .buffer
                .take()
                .map(|one| gone(&one))
                .into_iter()
                .collect();
            self.shown.remove(&handle);
            news.extend(self.begun_again(handle, id));
            return news;
        }
        match std::mem::take(&mut shown.is_newer) {
            true => self.newer(handle),
            false => Vec::new(),
        }
    }

    fn begun_again(&mut self, handle: Handle, id: i32) -> Vec<Body> {
        let mut windows: HashMap<Handle, i32> = self
            .shown
            .iter()
            .map(|(handle, shown)| (*handle, shown.id))
            .collect();
        windows.insert(handle, id);
        self.of(windows)
    }
}

type Printed = (Vec<Body>, MemoryFrame);

/// Puts the printed `image` into the memory of its window, with what the host is to hear of that memory before the frame.
/// There is a frame even where nothing is new, or nothing was printed: with it the host knows that it is its turn again.
fn put_printed(
    image: Option<Image>,
    (buffer, last_image, last): (&mut Option<Buffer>, &mut u32, &mut Vec<u8>),
    is_all: bool,
) -> io::Result<Option<Printed>> {
    let mut news = Vec::new();
    let mut new = None;
    if let Some(image) = image {
        let is_other = buffer.as_ref().is_none_or(|one| one.size != image.size);
        if is_other || is_all {
            news.extend(buffer.take().map(|one| gone(&one)));
            last.clear();
            *last_image += 1;
            news.push(buffer.insert(Buffer::new(*last_image, image.size)?).told());
        }
        let (width, height) = image.size;
        new = match last.is_empty() {
            true => Some([0, 0, width as i32, height as i32]),
            false => differs(last, &image.bytes, image.size),
        };
        if let (Some([left, top, right, bottom]), Some(buffer)) = (new, &mut *buffer) {
            let part = windows::Win32::Foundation::RECT {
                left,
                top,
                right,
                bottom,
            };
            let picture = Picture {
                width,
                height,
                bytes: &image.bytes,
                pitch: width as usize * 4,
                new: &[part],
            };
            buffer.put(&picture, false);
            *last = image.bytes;
        }
    }
    let Some(buffer) = buffer else {
        return Ok(None);
    };
    let [left, top, right, bottom] = new.unwrap_or_default();
    let changed = Some(Rect {
        left,
        top,
        right,
        bottom,
    });
    let (width, height) = buffer.size;
    let frame = MemoryFrame {
        width,
        height,
        layers: vec![MemoryLayer {
            image: buffer.image,
            right: width as f32,
            bottom: height as f32,
            place: Some(Rect {
                right: width as i32,
                bottom: height as i32,
                ..Rect::default()
            }),
            opaque: true,
            surface: PRINTED,
            changed,
            ..MemoryLayer::default()
        }],
        changed,
        ..MemoryFrame::default()
    };
    Ok(Some((news, frame)))
}

fn gone(buffer: &Buffer) -> Body {
    Body::LentBufferGone(LentBufferGone {
        image: buffer.image,
        ..LentBufferGone::default()
    })
}
