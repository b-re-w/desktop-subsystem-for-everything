//! What `dsl-open` does: asks DSL's service for an app, and starts the service when it does not
//! run. Nothing is asked again after a time: the service says when it takes requests, and
//! answers when the app was opened.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use dsl_integration_protocol::{
    decode, greet, send, Body, Distribution, OpenApp, ShareFolder, WatchDistributions,
};
use dsx_base::percent::decode_text;
use dsx_process::link_listener::connect;
use dsx_transport::Connection;

use super::{BUILD, ENTRIES};
use crate::{channels, places, starting};

/// What an entry asks for.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Asked {
    /// The service's state; `None` for the user's own.
    pub state: Option<PathBuf>,
    /// The folder with `dsl-hostd`; `None` for the one this program is in.
    pub programs: Option<PathBuf>,
    pub action: String,
    pub distribution: String,
    pub app: String,
    /// The host's paths, and URLs.
    pub files: Vec<String>,
}

const USAGE: &str =
    "usage: dsl-open [--state <folder>] [--action <id>] <distribution> <app> [<file or link>]...";

impl Asked {
    pub fn parse(arguments: impl IntoIterator<Item = OsString>) -> Result<Asked, String> {
        let mut asked = Asked::default();
        let mut arguments = arguments.into_iter();
        let text = |argument: OsString| {
            argument
                .into_string()
                .map_err(|argument| format!("{argument:?} is not text"))
        };
        asked.distribution = loop {
            let argument = text(arguments.next().ok_or(USAGE)?)?;
            match argument.as_str() {
                "--state" => asked.state = Some(arguments.next().ok_or(USAGE)?.into()),
                "--action" => asked.action = text(arguments.next().ok_or(USAGE)?)?,
                _ => break argument,
            }
        };
        asked.app = text(arguments.next().ok_or(USAGE)?)?;
        for file in arguments {
            asked.files.push(whole(&text(file)?)?);
        }
        Ok(asked)
    }
}

/// `file` as the service takes it: a link of the web and its like as it is, and a file by its
/// whole path, since the service runs in another folder.
fn whole(file: &str) -> Result<String, String> {
    let path = match file.get(..7) {
        Some(start) if start.eq_ignore_ascii_case("file://") => {
            let path = &file[7..];
            let path = path.strip_prefix("localhost").unwrap_or(path);
            let path = decode_text(path).ok_or_else(|| format!("{file} is no link to a file"))?;
            // `/C:/x` is `C:/x`.
            let drive = path.as_bytes().get(2) == Some(&b':');
            if cfg!(windows) && drive {
                path[1..].to_owned()
            } else {
                path
            }
        }
        _ if super::opening::is_url(file) => return Ok(file.to_owned()),
        _ => file.to_owned(),
    };
    let path = std::path::absolute(&path).map_err(|why| format!("{path}: {why}"))?;
    path.into_os_string()
        .into_string()
        .map_err(|path| format!("{path:?} is not text"))
}

/// Has the app opened, and waits until it is.
pub fn open(asked: &Asked) -> Result<(), String> {
    let state = asked.state.clone().or_else(places::state);
    let state = state.ok_or("this user has no folder for DSL's state")?;
    let connection = service(&state, asked)?;
    let body = Body::OpenApp(OpenApp {
        request: 1,
        distribution: asked.distribution.clone(),
        app: asked.app.clone(),
        action: asked.action.clone(),
        files: asked.files.clone(),
    });
    ask(connection, body)
}

/// Has the service that runs turn `what` of the host's on or off for `distribution`, and waits
/// until the distribution has it so. `false` when no service runs.
pub fn share(state: &Path, distribution: &str, what: &str, on: bool) -> Result<bool, String> {
    let Ok(mut connection) = connect(&channels::place(state, ENTRIES)) else {
        return Ok(false);
    };
    greet(&mut *connection, BUILD)?;
    let body = Body::ShareFolder(ShareFolder {
        request: 1,
        distribution: distribution.to_owned(),
        what: what.to_owned(),
        on,
    });
    ask(connection, body).map(|()| true)
}

/// How each distribution is while the service runs: now, and again at each change.
pub struct Distributions(Box<dyn Connection>);

impl Iterator for Distributions {
    type Item = Vec<Distribution>;

    fn next(&mut self) -> Option<Vec<Distribution>> {
        loop {
            let frame = self.0.recv(None).ok()?;
            if let Some(Body::Distributions(told)) = decode(&frame).ok()? {
                return Some(told.distributions);
            }
        }
    }
}

/// Follows how each distribution is. `None` when no service runs.
pub fn watch_distributions(state: &Path) -> Result<Option<Distributions>, String> {
    let Ok(mut connection) = connect(&channels::place(state, ENTRIES)) else {
        return Ok(None);
    };
    greet(&mut *connection, BUILD)?;
    send(
        &mut *connection,
        Body::WatchDistributions(WatchDistributions {}),
    )?;
    Ok(Some(Distributions(connection)))
}

/// Asks the service for something, and waits until it is done.
fn ask(mut connection: Box<dyn Connection>, body: Body) -> Result<(), String> {
    send(&mut *connection, body)?;
    loop {
        let frame = connection
            .recv(None)
            .map_err(|_| "DSL stopped before it was done".to_owned())?;
        if let Some(Body::Opened(opened)) = decode(&frame)? {
            return match opened.error.as_str() {
                "" => Ok(()),
                why => Err(why.to_owned()),
            };
        }
    }
}

/// A connection to the service, which is started when it does not run.
fn service(state: &Path, asked: &Asked) -> Result<Box<dyn Connection>, String> {
    let _runs = starting::ensure(state, asked.programs.as_deref())?;
    let mut connection = connect(&channels::place(state, ENTRIES))
        .map_err(|why| format!("DSL stopped before the app was opened: {why}"))?;
    greet(&mut *connection, BUILD)?;
    Ok(connection)
}

/// Tells the user why an app did not open.
pub fn tell(why: &str) {
    eprintln!("dsl-open: {why}");
    #[cfg(windows)]
    {
        use windows_sys::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONERROR, MB_OK};
        let wide = |text: &str| -> Vec<u16> { text.encode_utf16().chain([0]).collect() };
        // SAFETY: NUL-terminated text that outlives the call.
        unsafe {
            MessageBoxW(
                std::ptr::null_mut(),
                wide(why).as_ptr(),
                wide(crate::kernel::GUEST_NAME).as_ptr(),
                MB_OK | MB_ICONERROR,
            )
        };
    }
    #[cfg(target_os = "macos")]
    {
        // The text is an argument, so nothing in it is read as a script.
        let script = "on run argv\ndisplay alert \"DSL\" message (item 1 of argv)\nend run";
        let _ = std::process::Command::new("osascript")
            .args(["-e", script, why])
            .status();
    }
    #[cfg(target_os = "linux")]
    {
        let _ = std::process::Command::new("notify-send")
            .args(["--app-name=DSL", "--", crate::kernel::GUEST_NAME, why])
            .status();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(arguments: &[&str]) -> Result<Asked, String> {
        Asked::parse(arguments.iter().map(OsString::from))
    }

    #[test]
    fn lfr5_whatever_follows_the_app_is_a_file() {
        let asked = parse(&[
            "--action",
            "new",
            "ubuntu",
            "x.desktop",
            "--state",
            "mailto:a",
        ]);
        let asked = asked.unwrap();
        assert_eq!((asked.action.as_str(), asked.state), ("new", None));
        assert!(asked.files[0].ends_with("--state"));
        assert!(Path::new(&asked.files[0]).is_absolute());
        assert_eq!(asked.files[1], "mailto:a");
        assert!(parse(&["ubuntu"]).is_err());
    }

    #[test]
    fn lfr5_a_link_to_a_file_is_the_file() {
        if cfg!(windows) {
            assert_eq!(whole("file:///C:/a%20b.txt").unwrap(), r"C:\a b.txt");
        } else {
            assert_eq!(whole("file:///a%20b.txt").unwrap(), "/a b.txt");
            assert_eq!(whole("file://localhost/a").unwrap(), "/a");
        }
        assert_eq!(whole("https://x/%20").unwrap(), "https://x/%20");
    }
}
