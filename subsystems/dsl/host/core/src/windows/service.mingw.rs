//! The service's part in the windows: the place the guests' compositors reach.

use std::path::Path;
use std::sync::Arc;
use std::thread::JoinHandle;

use dsl_base_protocol::WINDOWS_LINK;
use dsx_process::link_listener::Carries;
use dsx_transport::Stop;

use super::handed::hand_over;
use crate::channels::{self, Caller};
use crate::looking::Looking;
use crate::parts::{Given, Part, Running};

/// The part of the service that has the guests' windows shown.
#[derive(Default)]
pub struct Windows {
    shown: Option<Shown>,
}

/// What runs while the guest does.
struct Shown {
    stop: Stop,
    link: (String, String),
    hands: Option<JoinHandle<()>>,
}

impl Drop for Shown {
    fn drop(&mut self) {
        self.stop.stop();
        if let Some(hands) = self.hands.take() {
            let _ = hands.join();
        }
    }
}

fn show(state: &Path, looking: &Arc<Looking>) -> Result<Shown, String> {
    let place = channels::link(state, WINDOWS_LINK);
    let mut guests = channels::bind(&place, Carries::Bytes, Caller::Guest)?;
    let stop = Stop::new();
    let (state, until, looking) = (state.to_owned(), stop.clone(), Arc::clone(looking));
    let hands = std::thread::Builder::new()
        .name("dsl-windows".into())
        .spawn(move || hand_over(&mut guests, &state, &until, &looking))
        .map_err(|why| why.to_string())?;
    Ok(Shown {
        stop,
        link: (WINDOWS_LINK.to_owned(), place),
        hands: Some(hands),
    })
}

impl Part for Windows {
    fn name(&self) -> &'static str {
        "windows"
    }

    fn prepare(&mut self, running: &Running<'_>) -> Result<Given, String> {
        // The place of a guest before has to be free first.
        self.shown = None;
        match show(running.state, &running.looking) {
            Ok(shown) => self.shown = Some(shown),
            // The distributions run all the same.
            Err(why) => eprintln!("dsl-hostd: the apps have no windows: {why}"),
        }
        Ok(Given::default())
    }

    fn links(&self) -> Vec<(String, String)> {
        self.shown.iter().map(|shown| shown.link.clone()).collect()
    }

    fn stopped(&mut self) {
        self.shown = None;
    }
}
