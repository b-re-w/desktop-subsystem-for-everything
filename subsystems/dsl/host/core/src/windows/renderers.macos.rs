//! The renderers on a Mac: each draws into the surfaces of the windows, which the window manager makes and
//! hands over by its Mach service.

use std::os::fd::OwnedFd;
use std::sync::Arc;

use dsx_protocol::renderer::types::{FramePath, Started};
use dsx_renderer::client::RendererClient;
use dsx_renderer::launch::{CurrentFds, UnixLauncher};
use dsx_renderer::supervise::RendererLauncher;
use dsx_renderer::GraphicsStreamKind;
use dsx_window::wm::present::Presenter;

use super::{Client, Shows, Starts};
use crate::windows::handed::beside;
use crate::windows::names::{PICTURES_ARGUMENT, RENDERER};

impl Client for RendererClient {
    type Stream = OwnedFd;

    fn draws(started: &Started) -> bool {
        started.frame_path() != FramePath::Nowhere
    }

    fn stream_came(&self, kind: GraphicsStreamKind, stream: OwnedFd) {
        self.stream_came(kind, stream);
    }

    fn forget_streams(&self) {
        self.forget_streams();
    }

    fn forget_display(&self, own: u32) {
        self.forget(own);
    }

    /// A window's title bar of the Mac's is over no part of its pictures.
    fn set_display_top(&self, _own: u32, _rows: u32) {}
}

/// What a renderer is started with.
pub struct OnThisComputer {
    pub presenter: Arc<Presenter>,
    /// The window manager's Mach service.
    pub pictures: String,
}

impl Starts for OnThisComputer {
    type Client = RendererClient;

    fn start(
        &self,
        _kernel: &str,
        shows: &Arc<Shows>,
    ) -> Result<(Arc<RendererClient>, Box<dyn RendererLauncher>), String> {
        let mut launcher = UnixLauncher::new(beside(RENDERER)?, CurrentFds::default());
        launcher.args = Some(vec![PICTURES_ARGUMENT.to_owned(), self.pictures.clone()]);
        let shows = Arc::clone(shows);
        let client = RendererClient::of_guest(
            Arc::clone(&self.presenter),
            Arc::clone(&launcher.sender),
            Box::new(move |own| shows.display(own)),
        );
        Ok((client, Box::new(launcher)))
    }
}
