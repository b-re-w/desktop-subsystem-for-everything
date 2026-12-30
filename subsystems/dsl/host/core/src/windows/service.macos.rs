//! The service's part in the windows on a Mac: the places the guests' compositors reach.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::thread::JoinHandle;

use dsl_base_protocol::{BUFFERS_LINK, PICTURES_LINK, WINDOWS_LINK};
use dsx_process::link_listener::Carries;
use dsx_transport::Listener;

use super::graphics::{self, GRAPHICS};
use super::handed::{beside, hand_all, Calls, Hands};
use super::names::VULKAN_FOLDER;
use crate::channels::{self, Caller};
use crate::kernels::Guest;
use crate::looking::Looking;
use crate::parts::{ForKernel, Given, Part, Running};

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
    /// The folder of the guests' graphics driver, where this Mac has a renderer for it.
    driver: Option<PathBuf>,
}

/// What runs while the guests do.
struct Shown {
    state: PathBuf,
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

/// Whether DSL is installed with the Vulkan that its renderer draws with.
fn has_vulkan() -> bool {
    beside(VULKAN_FOLDER).is_ok_and(|folder| folder.join("libvulkan.dylib").is_file())
}

fn show(state: &Path, looking: &Arc<Looking>) -> Result<Shown, String> {
    let mut shown = Shown {
        state: state.to_owned(),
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
            .spawn(move || hand_all(&mut guests, what, &through, ""))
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
        self.driver = graphics::driver(has_vulkan);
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

    /// The renderer is a kernel's own: its apps' pictures are called by numbers of that kernel, and
    /// what one kernel's apps do to it the others do not notice.
    fn for_kernel(&self, guest: &Guest) -> Result<ForKernel, String> {
        let mut own = ForKernel::default();
        let Some((shown, folder)) = self.shown.as_ref().zip(self.driver.as_ref()) else {
            return Ok(own);
        };
        own.given = graphics::given(folder);
        for (name, kind) in GRAPHICS {
            let place = channels::link_of(&shown.state, guest.number, name);
            let mut programs = channels::bind(&place, Carries::Bytes, Caller::Guest)?;
            own.links.push((name.to_owned(), place));
            own.at_end.close(programs.closer());
            let (ways, kernel) = (Arc::clone(&shown.ways), guest.kernel.clone());
            std::thread::Builder::new()
                .name(name.into())
                .spawn(move || hand_all(&mut programs, Calls::Graphics(kind), &ways, &kernel))
                .map_err(|why| why.to_string())?;
        }
        Ok(own)
    }

    fn stopped(&mut self) {
        self.shown = None;
    }
}
