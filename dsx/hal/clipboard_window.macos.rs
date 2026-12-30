//! The user's clipboard on a Mac, the general pasteboard, for a guest whose apps are desktop apps
//! ([`HostFormat`]), and what any other pasteboard has, such as that of a drag.
//!
//! macOS tells nobody that the pasteboard changed, only that another app came to the front, which is
//! what comes between copying in one and pasting in another. The change count is looked at then
//! ([`ClipboardWindow::open_formats`]), and nothing looks at it at any other time.
//!
//! What a guest copied is on the pasteboard by name, and is made when a program pastes it
//! ([`UserClipboard::offer`]). A guest that shows its apps as tasks has a clipboard of its own
//! ([`crate::clipboard`]).

use std::path::PathBuf;
use std::sync::{mpsc, Mutex, MutexGuard, OnceLock, PoisonError};

use block2::RcBlock;
use dsx_base::objc::{bytes_of, class, ns_data, ns_string, on_main, string_of};
use dsx_protocol::queue::Receiver;
use objc2::msg_send;
use objc2::rc::Retained;
use objc2::runtime::{AnyClass, AnyObject, ClassBuilder, Sel};
use objc2::sel;

use crate::clipboard::check_image;
use crate::clipboard_formats::HostFormat;

#[link(name = "AppKit", kind = "framework")]
extern "C" {}

/// Makes a format that was offered by its name alone, in the guests' form. It is called on the
/// main thread while a program waits for it, so it gives up by itself.
pub type Render = Box<dyn Fn(HostFormat) -> Option<Vec<u8>> + Send>;

const FILE_URL: &str = "public.file-url";
const PNG: &str = "public.png";
const TIFF: &str = "public.tiff";

/// What Mac programs call the formats a guest knows, but for files.
pub const NAMES: [&str; 5] = [
    "public.html",
    "public.rtf",
    "public.utf8-plain-text",
    PNG,
    TIFF,
];

/// `NSBitmapImageFileTypePNG`.
const FILE_TYPE_PNG: usize = 4;

/// What Mac programs have `format` under, the best first.
fn names(format: HostFormat) -> &'static [&'static str] {
    match format {
        HostFormat::Files => &[FILE_URL],
        HostFormat::Html => &NAMES[..1],
        HostFormat::Rtf => &NAMES[1..2],
        HostFormat::Text => &NAMES[2..3],
        HostFormat::Picture => &NAMES[3..],
    }
}

/// How many forms a guest's `format` is given to Mac programs in.
pub fn given_as(format: HostFormat) -> usize {
    names(format).len()
}

/// The list of `files`, by their whole paths, as [`UserClipboard::offer`] takes it.
pub fn file_list(files: &[String]) -> Vec<u8> {
    files.join("\0").into_bytes()
}

fn lock<T>(of: &Mutex<T>) -> MutexGuard<'_, T> {
    of.lock().unwrap_or_else(PoisonError::into_inner)
}

/// An image in another file format: PNG, or TIFF when `png` is false.
fn converted(image: &[u8], png: bool) -> Option<Vec<u8>> {
    // SAFETY: AppKit's own classes, and objects that live through the calls.
    let made = unsafe {
        let data = ns_data(image).ok()?;
        let rep: *mut AnyObject =
            msg_send![class(c"NSBitmapImageRep").ok()?, imageRepWithData: &*data];
        if rep.is_null() {
            return None;
        }
        let made: *mut AnyObject = if png {
            let none: *mut AnyObject = msg_send![class(c"NSDictionary").ok()?, dictionary];
            msg_send![rep, representationUsingType: FILE_TYPE_PNG, properties: none]
        } else {
            msg_send![rep, TIFFRepresentation]
        };
        bytes_of(made)
    };
    (!made.is_empty()).then_some(made)
}

/// The formats `board` has that a guest knows, what says the most first.
///
/// # Safety
///
/// `board` is an `NSPasteboard`, or null.
pub unsafe fn formats_of(board: *mut AnyObject) -> Vec<HostFormat> {
    if board.is_null() {
        return Vec::new();
    }
    let there: *mut AnyObject = msg_send![board, types];
    if there.is_null() {
        return Vec::new();
    }
    let has = |name: &&str| -> bool { msg_send![there, containsObject: &*ns_string(name)] };
    let mut formats = HostFormat::ALL.to_vec();
    formats.retain(|format| names(*format).iter().any(has));
    formats
}

/// The files `board` has.
///
/// # Safety
///
/// As [`formats_of`].
pub unsafe fn files_of(board: *mut AnyObject) -> Vec<PathBuf> {
    let (Ok(urls), Ok(arrays)) = (class(c"NSURL"), class(c"NSArray")) else {
        return Vec::new();
    };
    if board.is_null() {
        return Vec::new();
    }
    let classes: *mut AnyObject = msg_send![arrays, arrayWithObject: urls];
    let found: *mut AnyObject = msg_send![
        board,
        readObjectsForClasses: classes,
        options: std::ptr::null::<AnyObject>()
    ];
    let count: usize = if found.is_null() {
        0
    } else {
        msg_send![found, count]
    };
    (0..count)
        .filter_map(|at| {
            let url: *mut AnyObject = msg_send![found, objectAtIndex: at];
            let is_file: bool = msg_send![url, isFileURL];
            let path: *mut AnyObject = msg_send![url, path];
            is_file.then(|| PathBuf::from(string_of(path)))
        })
        .collect()
}

/// What `board` has in `format`, in the guests' form. Files are said by [`files_of`].
///
/// # Safety
///
/// As [`formats_of`].
pub unsafe fn read_from(board: *mut AnyObject, format: HostFormat) -> Option<Vec<u8>> {
    if board.is_null() || format == HostFormat::Files {
        return None;
    }
    names(format).iter().find_map(|name| {
        let data: *mut AnyObject = msg_send![board, dataForType: &*ns_string(name)];
        let bytes = bytes_of(data);
        if bytes.is_empty() {
            None
        } else if *name == TIFF {
            converted(&bytes, true)
        } else {
            Some(bytes)
        }
    })
}

/// All that `board` has but its files, in the guests' form.
///
/// # Safety
///
/// As [`formats_of`].
pub unsafe fn content_of(board: *mut AnyObject) -> Vec<(HostFormat, Vec<u8>)> {
    (formats_of(board).into_iter())
        .filter_map(|format| Some((format, read_from(board, format)?)))
        .collect()
}

/// `content` of a guest's as Mac programs have it under `name`, one of [`names`].
fn in_form(name: &str, content: &[u8]) -> Option<Vec<u8>> {
    match name {
        PNG => (check_image(content).ok()).map(|()| content.to_vec()),
        TIFF => converted(content, false),
        // Some apps end a copied text with a zero.
        _ => {
            let end = content.iter().rposition(|byte| *byte != 0);
            Some(content[..end.map_or(0, |end| end + 1)].to_vec())
        }
    }
}

/// What gives a pasteboard's content by name when a program asks for it.
struct Offer {
    render: Render,
    /// What was asked for, which stays when its guest ends.
    given: Vec<(HostFormat, Vec<u8>)>,
}

impl Offer {
    fn content(&mut self, format: HostFormat) -> Option<Vec<u8>> {
        if let Some((_, known)) = self.given.iter().find(|(of, _)| *of == format) {
            return Some(known.clone());
        }
        let content = (self.render)(format)?;
        self.given.push((format, content.clone()));
        Some(content)
    }
}

/// The offers whose providers a pasteboard has, by the provider.
static OFFERS: Mutex<Vec<(usize, Offer)>> = Mutex::new(Vec::new());

unsafe extern "C-unwind" fn provide(
    this: &AnyObject,
    _: Sel,
    _board: *mut AnyObject,
    item: *mut AnyObject,
    name: *mut AnyObject,
) {
    let key = this as *const AnyObject as usize;
    let name = string_of(name);
    let format = (HostFormat::ALL.into_iter()).find(|format| names(*format).contains(&&*name));
    // A panic must not unwind into AppKit.
    let made = std::panic::catch_unwind(|| {
        let mut offers = lock(&OFFERS);
        let (_, offer) = offers.iter_mut().find(|(of, _)| *of == key)?;
        in_form(&name, &offer.content(format?)?)
    });
    // Nothing is put there when there is nothing: the program sees that it failed.
    if let Ok(Some(content)) = made {
        if let Ok(data) = ns_data(&content) {
            let _: bool = msg_send![item, setData: &*data, forType: &*ns_string(&name)];
        }
    }
}

/// The pasteboard has something else now.
unsafe extern "C-unwind" fn finished(this: &AnyObject, _: Sel, _board: *mut AnyObject) {
    let key = this as *const AnyObject as usize;
    lock(&OFFERS).retain(|(of, _)| *of != key);
}

fn provider_class() -> Result<&'static AnyClass, String> {
    static CLASS: OnceLock<Result<&'static AnyClass, String>> = OnceLock::new();
    CLASS
        .get_or_init(|| {
            let mut builder = ClassBuilder::new(c"DSXClipProvider", class(c"NSObject")?)
                .ok_or("the clipboard's provider is there already")?;
            // SAFETY: the methods of `NSPasteboardItemDataProvider`, with its signatures.
            unsafe {
                builder.add_method(
                    sel!(pasteboard:item:provideDataForType:),
                    provide as unsafe extern "C-unwind" fn(_, _, _, _, _),
                );
                builder.add_method(
                    sel!(pasteboardFinishedWithDataProvider:),
                    finished as unsafe extern "C-unwind" fn(_, _, _),
                );
            }
            Ok(builder.register())
        })
        .clone()
}

/// The items for a pasteboard with `now` and, by name, `later`, which `render` makes, and what gives
/// that. Files are each an item, and the rest is one with the first of them. On the main thread, which
/// makes what is asked for.
pub fn items(
    now: &[(HostFormat, Vec<u8>)],
    later: &[HostFormat],
    render: Render,
) -> Result<(Vec<Retained<AnyObject>>, Retained<AnyObject>), String> {
    let new = || -> Result<Retained<AnyObject>, String> {
        // SAFETY: AppKit's own class.
        let item: Option<Retained<AnyObject>> =
            unsafe { msg_send![class(c"NSPasteboardItem")?, new] };
        item.ok_or_else(|| "the pasteboard has no room".to_owned())
    };
    let refused = || "the pasteboard did not take what was copied".to_owned();
    let files = (now.iter()).find(|(format, _)| *format == HostFormat::Files);
    let mut all = Vec::new();
    for path in files
        .map_or(&[][..], |(_, list)| list)
        .split(|byte| *byte == 0)
    {
        if path.is_empty() {
            continue;
        }
        let path = PathBuf::from(String::from_utf8_lossy(path).into_owned());
        let url = dsx_base::objc::file_url(&path)?;
        let item = new()?;
        // SAFETY: a live URL and item.
        let taken: bool = unsafe {
            let text: *mut AnyObject = msg_send![&*url, absoluteString];
            msg_send![&*item, setString: text, forType: &*ns_string(FILE_URL)]
        };
        if !taken {
            return Err(refused());
        }
        all.push(item);
    }
    if all.is_empty() {
        all.push(new()?);
    }
    let first = all[0].clone();
    let mut offer = Offer {
        render,
        given: Vec::new(),
    };
    for (format, content) in now {
        for name in names(*format)
            .iter()
            .filter(|_| *format != HostFormat::Files)
        {
            let Some(content) = in_form(name, content) else {
                continue;
            };
            let data = ns_data(&content)?;
            // SAFETY: a live item and data.
            let taken: bool =
                unsafe { msg_send![&*first, setData: &*data, forType: &*ns_string(name)] };
            if !taken {
                return Err(refused());
            }
        }
        offer.given.push((*format, content.clone()));
    }
    // SAFETY: the class above, and AppKit's; the provider lives as long as the caller keeps it.
    unsafe {
        let provider: Option<Retained<AnyObject>> = msg_send![provider_class()?, new];
        let provider = provider.ok_or("nothing gives what was copied")?;
        let types: Option<Retained<AnyObject>> = msg_send![class(c"NSMutableArray")?, new];
        let types = types.ok_or("AppKit could not make an array")?;
        for name in later.iter().flat_map(|format| names(*format)) {
            let _: () = msg_send![&*types, addObject: &*ns_string(name)];
        }
        if !later.is_empty() {
            let taken: bool = msg_send![&*first, setDataProvider: &*provider, forTypes: &*types];
            if !taken {
                return Err(refused());
            }
        }
        lock(&OFFERS).push((Retained::as_ptr(&provider) as usize, offer));
        Ok((all, provider))
    }
}

/// Nothing more is asked of `provider`, whose pasteboard is over.
pub fn over(provider: &AnyObject) {
    let key = provider as *const AnyObject as usize;
    lock(&OFFERS).retain(|(of, _)| *of != key);
}

/// What this program put on the general pasteboard last.
#[derive(Default)]
struct Own {
    /// The change count since then.
    count: Option<isize>,
    /// The provider, which the pasteboard holds only weakly.
    provider: Option<Held>,
    /// The change count that was looked at last.
    seen: isize,
}

/// A provider, which is used on the main thread alone.
struct Held(Retained<AnyObject>);

// SAFETY: only the main thread sends it messages; others only keep it.
unsafe impl Send for Held {}

static OWN: Mutex<Own> = Mutex::new(Own {
    count: None,
    provider: None,
    seen: 0,
});

fn general() -> *mut AnyObject {
    match class(c"NSPasteboard") {
        // SAFETY: a class method that takes nothing.
        Ok(boards) => unsafe { msg_send![boards, generalPasteboard] },
        Err(_) => std::ptr::null_mut(),
    }
}

fn change_count() -> isize {
    let board = general();
    if board.is_null() {
        return 0;
    }
    // SAFETY: the general pasteboard.
    unsafe { msg_send![board, changeCount] }
}

/// Does `work` on the main thread and waits for it. Not to be called there.
fn there<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> Option<T> {
    let (done, answer) = mpsc::channel();
    on_main(move || {
        let _ = done.send(work());
    });
    answer.recv().ok()
}

/// Puts `items` on the general pasteboard in place of what is there, whose content `provider` gives. On
/// the main thread.
fn put(items: &[Retained<AnyObject>], provider: Retained<AnyObject>) -> Result<(), String> {
    let board = general();
    if board.is_null() {
        return Err("there is no pasteboard".to_owned());
    }
    // SAFETY: AppKit's own classes, on the main thread.
    let taken = unsafe {
        let _: isize = msg_send![board, clearContents];
        let all: Option<Retained<AnyObject>> = msg_send![class(c"NSMutableArray")?, new];
        let all = all.ok_or("AppKit could not make an array")?;
        for item in items {
            let _: () = msg_send![&*all, addObject: &**item];
        }
        let taken: bool = msg_send![board, writeObjects: &*all];
        taken
    };
    let mut own = lock(&OWN);
    let count = change_count();
    own.seen = count;
    own.count = Some(count);
    own.provider = Some(Held(provider));
    taken
        .then_some(())
        .ok_or_else(|| "the pasteboard did not take what was copied".to_owned())
}

/// Hears of what the user copies while this lives.
pub struct ClipboardWindow {
    observer: usize,
}

impl ClipboardWindow {
    /// The receiver gets the formats of what the user copied, and none of its content, from when
    /// another app came to the front. The main thread runs the application. Names of a window and a thread
    /// are for hosts that need them.
    pub fn open_formats(
        _class: &'static str,
        _thread: &str,
    ) -> Result<(ClipboardWindow, Receiver<Vec<HostFormat>>), String> {
        let (tell, changes) = dsx_protocol::queue::channel();
        let look = move || {
            let count = change_count();
            let mut own = lock(&OWN);
            if std::mem::replace(&mut own.seen, count) == count || own.count == Some(count) {
                return;
            }
            drop(own);
            // SAFETY: the general pasteboard.
            let _ = tell.send(unsafe { formats_of(general()) });
        };
        let observer = there(move || watch(look)).ok_or("the main thread does not run")??;
        Ok((ClipboardWindow { observer }, changes))
    }

    pub fn clipboard(&self) -> UserClipboard {
        UserClipboard
    }
}

/// `NSWorkspace`'s own notification centre.
unsafe fn center() -> Result<*mut AnyObject, String> {
    let workspace: *mut AnyObject = msg_send![class(c"NSWorkspace")?, sharedWorkspace];
    let center: *mut AnyObject = msg_send![workspace, notificationCenter];
    (!center.is_null())
        .then_some(center)
        .ok_or_else(|| "nobody says which app is in front".to_owned())
}

/// Calls `look` each time another app comes to the front. Gives the observer, retained. On the main
/// thread.
fn watch(look: impl Fn() + 'static) -> Result<usize, String> {
    let came = RcBlock::new(move |_note: *mut AnyObject| look());
    // SAFETY: AppKit's own classes; the block is copied by the call.
    unsafe {
        let center = center()?;
        let main_queue: *mut AnyObject = msg_send![class(c"NSOperationQueue")?, mainQueue];
        let none: *mut AnyObject = std::ptr::null_mut();
        let observer: Option<Retained<AnyObject>> = msg_send![
            center,
            addObserverForName: &*ns_string("NSWorkspaceDidActivateApplicationNotification"),
            object: none,
            queue: main_queue,
            usingBlock: &*came
        ];
        observer
            .map(|observer| Retained::into_raw(observer) as usize)
            .ok_or_else(|| "nobody says which app is in front".to_owned())
    }
}

impl Drop for ClipboardWindow {
    fn drop(&mut self) {
        let observer = self.observer;
        on_main(move || {
            // SAFETY: retained by `watch`, and let go of once here.
            unsafe {
                if let Some(observer) = Retained::from_raw(observer as *mut AnyObject) {
                    if let Ok(center) = center() {
                        let _: () = msg_send![center, removeObserver: &*observer];
                    }
                }
            }
        });
    }
}

/// The user's clipboard.
#[derive(Debug, Clone, Copy)]
pub struct UserClipboard;

impl UserClipboard {
    /// The formats of what the clipboard holds now.
    pub fn formats(&self) -> Vec<HostFormat> {
        // SAFETY: the general pasteboard.
        unsafe { formats_of(general()) }
    }

    /// The files the user copied.
    pub fn files(&self) -> Vec<PathBuf> {
        // SAFETY: as above.
        unsafe { files_of(general()) }
    }

    /// What the clipboard holds in `format`, in the guests' form. Files are said by
    /// [`files`](Self::files).
    pub fn read_as(&self, format: HostFormat) -> Option<Vec<u8>> {
        // SAFETY: as above.
        unsafe { read_from(general(), format) }
    }

    /// Puts what a guest copied on the clipboard: `now` with its content, and `later` by its name,
    /// which `render` makes when a program asks for it. Both are in the guests' form, but for the
    /// list of files ([`file_list`]). Not on the main thread.
    pub fn offer(
        &self,
        now: &[(HostFormat, Vec<u8>)],
        later: &[HostFormat],
        render: Render,
    ) -> Result<(), String> {
        let (now, later) = (now.to_vec(), later.to_vec());
        there(move || {
            let (items, provider) = items(&now, &later, render)?;
            put(&items, provider)
        })
        .unwrap_or_else(|| Err("the main thread does not run".to_owned()))
    }

    /// The guest cannot make what it offered any more: what a program asked for stays, and the rest
    /// goes. Nothing happens when another program's clip is there. Not on the main thread.
    pub fn end_offer(&self) -> Result<(), String> {
        there(|| {
            let provider = {
                let mut own = lock(&OWN);
                if own.count != Some(change_count()) {
                    return Ok(());
                }
                own.provider.take()
            };
            let Some(Held(provider)) = provider else {
                return Ok(());
            };
            let key = Retained::as_ptr(&provider) as usize;
            let kept = {
                let mut offers = lock(&OFFERS);
                let at = offers.iter().position(|(of, _)| *of == key);
                at.map(|at| offers.swap_remove(at).1.given)
            };
            let (items, provider) = items(&kept.unwrap_or_default(), &[], Box::new(|_| None))?;
            put(&items, provider)
        })
        .unwrap_or_else(|| Err("the main thread does not run".to_owned()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn l_fr5_each_format_has_a_name_that_mac_programs_know() {
        for format in HostFormat::ALL {
            assert_eq!(given_as(format), names(format).len());
            assert!(names(format).iter().all(|name| name.starts_with("public.")));
        }
        let all: Vec<&str> = (HostFormat::ALL.into_iter())
            .filter(|format| *format != HostFormat::Files)
            .flat_map(|format| names(format).iter().copied())
            .collect();
        assert_eq!(all, NAMES);
    }

    #[test]
    fn l_fr5_a_text_that_ends_with_a_zero_has_none_on_the_pasteboard() {
        let text = in_form("public.utf8-plain-text", b"a\0b\0\0");
        assert_eq!(text.as_deref(), Some(&b"a\0b"[..]));
        assert_eq!(in_form(PNG, b"no picture"), None);
    }

    #[test]
    fn l_fr5_what_was_made_once_is_not_asked_for_again() {
        let asked = std::sync::Arc::new(Mutex::new(0));
        let counts = std::sync::Arc::clone(&asked);
        let mut offer = Offer {
            render: Box::new(move |format| {
                *lock(&counts) += 1;
                (format == HostFormat::Html).then(|| b"<b>".to_vec())
            }),
            given: Vec::new(),
        };
        assert_eq!(
            offer.content(HostFormat::Html).as_deref(),
            Some(&b"<b>"[..])
        );
        assert_eq!(
            offer.content(HostFormat::Html).as_deref(),
            Some(&b"<b>"[..])
        );
        assert_eq!(*lock(&asked), 1);
        assert_eq!(offer.content(HostFormat::Rtf), None);
        assert_eq!(offer.given.len(), 1);
    }
}
