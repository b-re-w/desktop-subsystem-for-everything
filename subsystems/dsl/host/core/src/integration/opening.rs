//! The service's end of the two connections of `integration.proto`: the guest, which says which
//! apps there are and opens what it is asked to, and the entries of the host's start menu, which ask for an app. An entry waits until the guest has started and its
//! app was opened; it is told the reason when it was not.

use std::collections::HashMap;
use std::path::Path;
use std::sync::mpsc;
use std::sync::{Condvar, Mutex, PoisonError};

use dsl_integration_protocol::{answer, decode, encode, send, Body, OpenApp, Opened};
use dsx_transport::{Connection, FrameSender};

use super::menu::Menu;
use super::shares::AllShares;
use super::{lock, say, BUILD};

#[derive(Default)]
struct Guest {
    /// The connection to the guest, while there is one, and its number.
    sender: Option<(u64, Box<dyn FrameSender>)>,
    connections: u64,
    requests: u64,
    waiting: HashMap<u64, mpsc::Sender<String>>,
    /// The guest is gone for good.
    over: bool,
}

pub struct Opening {
    menu: Mutex<Menu>,
    shares: AllShares,
    guest: Mutex<Guest>,
    came: Condvar,
}

impl Opening {
    pub fn new(menu: Menu, shares: AllShares) -> Opening {
        Opening {
            menu: Mutex::new(menu),
            shares,
            guest: Mutex::default(),
            came: Condvar::new(),
        }
    }

    /// The guest's first program, until it goes away.
    pub fn serve_guest(&self, mut connection: Box<dyn Connection>) {
        if let Err(why) = answer(&mut *connection, BUILD) {
            return say(&format!("the guest is turned away: {why}"));
        }
        let Some(sender) = connection.try_clone_sender() else {
            return say("the guest's connection is of one way");
        };
        let number = {
            let mut guest = lock(&self.guest);
            guest.connections += 1;
            let number = guest.connections;
            guest.sender = Some((number, sender));
            number
        };
        self.came.notify_all();
        while let Ok(frame) = connection.recv(None) {
            match decode(&frame) {
                Ok(Some(Body::Apps(apps))) => lock(&self.menu).take(apps),
                Ok(Some(Body::Opened(opened))) => {
                    let asked = lock(&self.guest).waiting.remove(&opened.request);
                    if let Some(asked) = asked {
                        let _ = asked.send(opened.error);
                    }
                }
                Ok(_) => {}
                Err(why) => {
                    say(&format!("the guest is not understood: {why}"));
                    break;
                }
            }
        }
        let mut guest = lock(&self.guest);
        if guest.sender.as_ref().is_some_and(|(own, _)| *own == number) {
            guest.sender = None;
            // Whoever waits hears that no answer comes.
            guest.waiting.clear();
        }
    }

    /// An entry of the start menu.
    pub fn serve_entry(&self, mut connection: Box<dyn Connection>) {
        if let Err(why) = answer(&mut *connection, BUILD) {
            return say(&format!("an entry is turned away: {why}"));
        }
        let Ok(frame) = connection.recv(None) else {
            return;
        };
        match decode(&frame) {
            Ok(Some(Body::OpenApp(asked))) => {
                let request = asked.request;
                let error = self.open(asked).err().unwrap_or_default();
                let _ = send(&mut *connection, Body::Opened(Opened { request, error }));
            }
            Ok(_) => {}
            Err(why) => say(&format!("an entry is not understood: {why}")),
        }
    }

    fn open(&self, mut asked: OpenApp) -> Result<(), String> {
        let shares = self
            .shares
            .get(&asked.distribution)
            .ok_or_else(|| format!("{} is not installed", asked.distribution))?;
        for file in &mut asked.files {
            if is_url(file) {
                continue;
            }
            *file = shares.told(Path::new(file)).ok_or_else(|| {
                format!(
                    "{} does not see {file}; `dsl share` shares its folder",
                    asked.distribution
                )
            })?;
        }
        let (tells, told) = mpsc::channel();
        self.ask(|request| {
            asked.request = request;
            (Body::OpenApp(asked), Some(tells))
        })?;
        match told.recv() {
            Ok(error) if error.is_empty() => Ok(()),
            Ok(error) => Err(error),
            Err(_) => Err("the guest stopped before it was opened".into()),
        }
    }

    /// Sends the guest a message, once it is there to take it.
    pub(super) fn ask(
        &self,
        body: impl FnOnce(u64) -> (Body, Option<mpsc::Sender<String>>),
    ) -> Result<(), String> {
        let mut guest = lock(&self.guest);
        while guest.sender.is_none() && !guest.over {
            guest = (self.came.wait(guest)).unwrap_or_else(PoisonError::into_inner);
        }
        guest.requests += 1;
        let request = guest.requests;
        let (body, waits) = body(request);
        let over = guest.over;
        let sent = match &mut guest.sender {
            Some((_, sender)) if !over => sender.send(&encode(body)),
            _ => return Err("DSL stops".into()),
        };
        sent.map_err(|why| format!("the guest cannot be asked: {why}"))?;
        if let Some(waits) = waits {
            guest.waiting.insert(request, waits);
        }
        Ok(())
    }

    /// The guest is gone: nobody waits for it any more.
    pub fn over(&self) {
        let mut guest = lock(&self.guest);
        guest.over = true;
        guest.sender = None;
        guest.waiting.clear();
        self.came.notify_all();
    }
}

/// Whether `text` is a URL of a scheme an app is opened with, and no path: a scheme has two
/// letters or more, and a drive one.
pub(super) fn is_url(text: &str) -> bool {
    text.split_once(':').is_some_and(|(scheme, _)| {
        scheme.len() > 1
            && scheme.starts_with(|c: char| c.is_ascii_alphabetic())
            && scheme
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || b"+-.".contains(&byte))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::integration::shares::Shares;
    use dsl_integration_protocol::greet;
    use dsx_transport::memory::connection_pair;
    use std::sync::Arc;

    fn opening() -> Arc<Opening> {
        let shares = [("ubuntu".to_owned(), Shares::default())].into();
        Arc::new(Opening::new(Menu::nowhere(), shares))
    }

    /// Asks as an entry does, and gives the answer.
    fn entry(opening: &Arc<Opening>, asked: OpenApp) -> std::thread::JoinHandle<String> {
        let (mut ours, theirs) = connection_pair();
        let opening = Arc::clone(opening);
        std::thread::spawn(move || {
            let serving = std::thread::spawn(move || opening.serve_entry(Box::new(theirs)));
            greet(&mut ours, "entry").unwrap();
            send(&mut ours, Body::OpenApp(asked)).unwrap();
            let answer = decode(&ours.recv(None).unwrap()).unwrap();
            serving.join().unwrap();
            match answer {
                Some(Body::Opened(opened)) if opened.request == 7 => opened.error,
                other => panic!("{other:?}"),
            }
        })
    }

    fn asked(files: &[&str]) -> OpenApp {
        OpenApp {
            request: 7,
            distribution: "ubuntu".into(),
            app: "org.x.desktop".into(),
            action: String::new(),
            files: files.iter().map(|file| (*file).to_owned()).collect(),
        }
    }

    #[test]
    fn lfr5_an_entry_waits_for_the_guest_and_hears_how_it_went() {
        let opening = opening();
        // Nobody runs yet: the entry waits for the guest to come.
        let waits = entry(&opening, asked(&["https://example.org/a b"]));
        let (mut guest, theirs) = connection_pair();
        let serving = {
            let opening = Arc::clone(&opening);
            std::thread::spawn(move || opening.serve_guest(Box::new(theirs)))
        };
        greet(&mut guest, "guest").unwrap();
        let Some(Body::OpenApp(open)) = decode(&guest.recv(None).unwrap()).unwrap() else {
            panic!("the guest was not asked");
        };
        assert_eq!(open.files, ["https://example.org/a b"]);
        let opened = Opened {
            request: open.request,
            error: "no".into(),
        };
        send(&mut guest, Body::Opened(opened)).unwrap();
        assert_eq!(waits.join().unwrap(), "no");

        // The guest goes away before it answers.
        let waits = entry(&opening, asked(&[]));
        guest.recv(None).unwrap();
        drop(guest);
        assert!(!waits.join().unwrap().is_empty());
        serving.join().unwrap();
    }

    #[test]
    fn x_fr21_a_file_the_distribution_does_not_see_is_not_opened() {
        let opening = opening();
        let why = entry(&opening, asked(&["/secret/a.txt"])).join().unwrap();
        assert!(why.contains("does not see"), "{why}");
    }

    #[test]
    fn lfr5_a_path_with_a_drive_is_no_url() {
        assert!(is_url("mailto:a@b"));
        assert!(is_url("https://x"));
        for path in [r"C:\a", "/a:b", "a b:c"] {
            assert!(!is_url(path), "{path}");
        }
    }
}
