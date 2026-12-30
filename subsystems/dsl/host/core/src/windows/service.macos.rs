//! The service's part in the windows on a Mac: the places the guests' compositors reach.

use std::path::Path;
use std::sync::Arc;
use std::thread::JoinHandle;

use dsl_base_protocol::{BUFFERS_LINK, PICTURES_LINK, WINDOWS_LINK};
use dsx_process::link_listener::Carries;

use super::handed::{hand_all, Calls, Hands};
use crate::channels::{self, Caller};
use crate::looking::Looking;
use crate::parts::{Given, Part, Running};

/// The places, by the names the guests know them by, and what each is for.
const PLACES: [(&str, Calls); 3] = [
    (WINDOWS_LINK, Calls::Windows),
    (BUFFERS_LINK, Calls::Frames),
    (PICTURES_LINK, Calls::Pictures),
];

/// The part of the service that has the guests' windows shown.
#[derive(Default)]
pub struct Windows {
    shown: Option<Shown>,
}

/// What runs while the guests do.
struct Shown {
    links: Vec<(String, String)>,
    ways: Arc<Hands>,
    hands: Vec<JoinHandle<()>>,
}

impl Drop for Shown {
    fn drop(&mut self) {
        self.ways.stop();
        for hand in self.hands.drain(..) {
            let _ = hand.join();
        }
    }
}

fn show(state: &Path, looking: &Arc<Looking>) -> Result<Shown, String> {
    let mut shown = Shown {
        links: Vec::new(),
        ways: Arc::new(Hands::new(state, looking)),
        hands: Vec::new(),
    };
    for (name, what) in PLACES {
        let place = channels::link(state, name);
        let mut guests = channels::bind(&place, Carries::Bytes, Caller::Guest)?;
        let through = Arc::clone(&shown.ways);
        let hand = std::thread::Builder::new()
            .name(name.into())
            .spawn(move || hand_all(&mut guests, what, &through))
            .map_err(|why| why.to_string())?;
        shown.hands.push(hand);
        shown.links.push((name.to_owned(), place));
    }
    Ok(shown)
}

impl Part for Windows {
    fn name(&self) -> &'static str {
        "windows"
    }

    fn prepare(&mut self, running: &Running<'_>) -> Result<Given, String> {
        // The places of a guest before have to be free first.
        self.shown = None;
        match show(running.state, &running.looking) {
            Ok(shown) => self.shown = Some(shown),
            // The distributions run all the same.
            Err(why) => {
                eprintln!("dsl-hostd: the apps have no windows: {why}");
                return Ok(Given::default());
            }
        }
        Ok(Given {
            arguments: vec!["--link-memory".to_owned(), format!("{PICTURES_LINK}=write")],
            ..Given::default()
        })
    }

    fn links(&self) -> Vec<(String, String)> {
        (self.shown.as_ref())
            .map(|shown| shown.links.clone())
            .unwrap_or_default()
    }

    fn stopped(&mut self) {
        self.shown = None;
    }
}
