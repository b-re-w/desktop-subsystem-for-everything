//! `dsl-open` as the program of an app's bundle: the bundle says which app it opens, and the
//! files and links that the Finder opens with it come as events, which the application's run
//! loop gives before it says that the launch is over.

use std::path::PathBuf;
use std::sync::Mutex;

use dsl_host_core::integration::opener::{self, Asked};
use dsx_base::app_bundle::plist_string;
use dsx_base::objc::{class, on_main, string_of};
use objc2::msg_send;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ClassBuilder, Sel};
use objc2::sel;

#[link(name = "AppKit", kind = "framework")]
extern "C" {}

/// What the bundle opens, with the files that came so far.
static ASKED: Mutex<Option<Asked>> = Mutex::new(None);

/// What the bundle this program is in says. `None` when it is in no bundle of DSL's.
pub fn asked() -> Option<Asked> {
    let own = std::env::current_exe().ok()?;
    let plist = own.parent()?.parent()?.join("Info.plist");
    let text = std::fs::read_to_string(plist).ok()?;
    Some(Asked {
        state: plist_string(&text, "DSLState").map(PathBuf::from),
        programs: Some(plist_string(&text, "DSLPrograms")?.into()),
        action: String::new(),
        distribution: plist_string(&text, "DSLDistribution")?,
        app: plist_string(&text, "DSLApp")?,
        files: Vec::new(),
    })
}

fn told() -> std::sync::MutexGuard<'static, Option<Asked>> {
    ASKED.lock().unwrap_or_else(|held| held.into_inner())
}

unsafe extern "C-unwind" fn open_urls(
    _this: *mut AnyObject,
    _command: Sel,
    _application: *mut AnyObject,
    urls: *mut AnyObject,
) {
    let count: usize = msg_send![urls, count];
    let mut files = Vec::with_capacity(count);
    for index in 0..count {
        let url: *mut AnyObject = msg_send![urls, objectAtIndex: index];
        let is_file: bool = msg_send![url, isFileURL];
        let text: *mut AnyObject = if is_file {
            msg_send![url, path]
        } else {
            msg_send![url, absoluteString]
        };
        files.push(string_of(text));
    }
    if let Some(asked) = told().as_mut() {
        asked.files.extend(files);
    }
}

unsafe extern "C-unwind" fn launched(
    _this: *mut AnyObject,
    _command: Sel,
    _notification: *mut AnyObject,
) {
    let Some(asked) = told().take() else {
        return;
    };
    // The run loop goes on, so that the program answers the system while the guest starts.
    std::thread::spawn(move || {
        let done = opener::open(&asked);
        if let Err(why) = &done {
            opener::tell(why);
        }
        let code = i32::from(done.is_err());
        on_main(move || std::process::exit(code));
    });
}

/// Opens what the bundle says, and ends the program.
pub fn run(asked: Asked) -> ! {
    *told() = Some(asked);
    let run = || -> Result<(), String> {
        // SAFETY: AppKit's own classes on the main thread, methods of the signatures the
        // delegate's protocol names, and a delegate that lives until the program ends.
        unsafe {
            let mut builder = ClassBuilder::new(c"DSLOpenDelegate", class(c"NSObject")?)
                .ok_or("the application's delegate is there already")?;
            builder.add_method(
                sel!(application:openURLs:),
                open_urls as unsafe extern "C-unwind" fn(_, _, _, _),
            );
            builder.add_method(
                sel!(applicationDidFinishLaunching:),
                launched as unsafe extern "C-unwind" fn(_, _, _),
            );
            let delegate: Option<Retained<AnyObject>> = msg_send![builder.register(), new];
            let delegate = delegate.ok_or("the application's delegate cannot be made")?;
            let application: Option<Retained<AnyObject>> =
                msg_send![class(c"NSApplication")?, sharedApplication];
            let application = application.ok_or("this program cannot be an application")?;
            let _: () = msg_send![&*application, setDelegate: &*delegate];
            let _: () = msg_send![&*application, run];
        }
        Ok(())
    };
    if let Err(why) = run() {
        opener::tell(&why);
    }
    std::process::exit(1)
}
