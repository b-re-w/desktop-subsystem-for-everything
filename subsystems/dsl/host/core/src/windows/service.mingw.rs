//! The service's part in the windows: the places the guests' compositors reach, and those of the
//! apps that draw with the GPU.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::thread::JoinHandle;

use dsl_base_protocol::WINDOWS_LINK;
use dsx_process::link_listener::{Carries, LinkListener};
use dsx_renderer::vulkan_driver;
use dsx_transport::Listener;

use super::graphics::{self, GRAPHICS};
use super::handed::{hand_graphics, hand_windows, Hands};
use crate::channels::{self, Caller};
use crate::kernels::Guest;
use crate::looking::Looking;
use crate::parts::{ForKernel, Given, Part, Running};

/// The part of the service that has the guests' windows shown.
#[derive(Default)]
pub struct Windows {
    shown: Option<Shown>,
    /// The folder of the guests' graphics driver, where this computer has a renderer for it.
    driver: Option<PathBuf>,
}

/// What runs while the guest does.
struct Shown {
    state: PathBuf,
    link: (String, String),
    ways: Arc<Hands>,
    hands: Option<JoinHandle<()>>,
}

impl Drop for Shown {
    fn drop(&mut self) {
        self.ways.stop();
        if let Some(hands) = self.hands.take() {
            let _ = hands.join();
        }
    }
}

fn show(state: &Path, looking: &Arc<Looking>) -> Result<Shown, String> {
    let place = channels::link(state, WINDOWS_LINK);
    let mut guests = channels::bind(&place, Carries::Bytes, Caller::Guest)?;
    let ways = Arc::new(Hands::new(state, looking));
    let through = Arc::clone(&ways);
    let hands = std::thread::Builder::new()
        .name("dsl-windows".into())
        .spawn(move || hand_windows(&mut guests, &through))
        .map_err(|why| why.to_string())?;
    Ok(Shown {
        state: state.to_owned(),
        link: (WINDOWS_LINK.to_owned(), place),
        ways,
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
        self.driver = graphics::driver(vulkan_driver::has_loader).filter(|_| self.shown.is_some());
        Ok(Given::default())
    }

    fn links(&self) -> Vec<(String, String)> {
        self.shown.iter().map(|shown| shown.link.clone()).collect()
    }

    /// The renderer is a kernel's own: its apps' pictures are called by numbers of that kernel, and
    /// what one kernel's apps do to it the others do not notice.
    fn for_kernel(&self, guest: &Guest) -> Result<ForKernel, String> {
        let mut own = ForKernel::default();
        let Some((shown, folder)) = self.shown.as_ref().zip(self.driver.as_ref()) else {
            return Ok(own);
        };
        let mut places: Vec<LinkListener> = Vec::new();
        for (name, _) in GRAPHICS {
            let place = channels::link_of(&shown.state, guest.number, name);
            places.push(channels::bind(&place, Carries::Bytes, Caller::Guest)?);
            own.links.push((name.to_owned(), place));
        }
        own.at_end.close(places[0].closer());
        own.given = graphics::given(folder);
        let (ways, kernel) = (Arc::clone(&shown.ways), guest.kernel.clone());
        std::thread::Builder::new()
            .name("dsl-graphics".into())
            .spawn(move || hand_graphics(&mut places, &ways, &kernel))
            .map_err(|why| why.to_string())?;
        Ok(own)
    }

    fn stopped(&mut self) {
        self.shown = None;
    }
}
