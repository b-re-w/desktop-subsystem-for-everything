//! The renderers on Windows: each draws into the textures of the windows, which the window manager makes on
//! the GPU of the primary monitor.

use std::os::windows::io::OwnedHandle;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use dsx_hal::graphics_state::GraphicsState;
use dsx_hal::render_gpu::host::display_sources;
use dsx_hal::render_gpu::request::{choose, GpuRequest, Luid};
use dsx_hal::render_gpu::RenderGpu;
use dsx_process::link_listener::Carries;
use dsx_protocol::renderer::types::Started;
use dsx_renderer::adapter::DisplayPresenter;
use dsx_renderer::client::{ProgramLauncher, RendererClient, RendererProcess, Ways};
use dsx_renderer::supervise::RendererLauncher;
use dsx_renderer::words::graphics_state_of;
use dsx_renderer::GraphicsStreamKind;
use dsx_transport::Listener;
use dsx_window::compositor::frame_display::{holds_no_secure_layer, task_display};
use dsx_window::compositor::frames::{DisplaySink, FrameRouter};
use dsx_window::compositor::hosts::RemoteWindow;

use super::{Client, Shows, Starts};
use crate::channels::{self, Caller};
use crate::windows::names::{self, RENDERER};

/// The way of a renderer's frames to the windows.
type Router = Arc<FrameRouter<RemoteWindow>>;

/// Takes the frames of one renderer to the windows.
struct ToWindows {
    shows: Arc<Shows>,
    router: Router,
}

impl DisplaySink for ToWindows {
    fn target(&self, own: u32, width: u32, height: u32) -> Option<isize> {
        let open = holds_no_secure_layer(own);
        let display = self.shows.display(task_display(own))?;
        self.router.target_of(display, open, width, height)
    }

    fn set(&self, own: u32) -> u32 {
        let display = self.shows.display(task_display(own));
        display.map_or(0, |display| self.router.set_of(display))
    }

    fn frame(&self, own: u32, content: (u32, u32)) {
        if let Some(display) = self.shows.display(task_display(own)) {
            self.router.frame_of(display, content);
        }
    }

    /// Never called: the renderer is another process, and writes the rows where
    /// [`DisplaySink::pixel_target`] says.
    fn pixels(&self, _: u32, _: u32, _: u32, _: &[u8]) {}

    fn pixel_target(&self, own: u32, width: u32, height: u32) -> Option<isize> {
        let open = holds_no_secure_layer(own);
        let display = self.shows.display(task_display(own))?;
        self.router.pixel_target_of(display, open, width, height)
    }
}

impl Client for RendererClient {
    type Stream = OwnedHandle;

    fn draws(started: &Started) -> bool {
        !matches!(graphics_state_of(started), GraphicsState::Unavailable(_))
    }

    fn stream_came(&self, kind: GraphicsStreamKind, pipe: OwnedHandle) {
        self.stream_came(kind, pipe);
    }

    fn forget_streams(&self) {
        self.forget_streams();
    }

    fn forget_display(&self, own: u32) {
        DisplayPresenter::forget_display(self, own);
    }

    fn set_display_top(&self, own: u32, rows: u32) {
        self.set_display_top(own, rows);
    }
}

/// What a renderer is started with.
pub struct OnThisComputer {
    pub state: PathBuf,
    pub router: Router,
}

impl Starts for OnThisComputer {
    type Client = RendererClient;

    fn start(
        &self,
        kernel: &str,
        shows: &Arc<Shows>,
    ) -> Result<(Arc<RendererClient>, Box<dyn RendererLauncher>), String> {
        let program = std::env::current_exe().map_err(|why| why.to_string())?;
        let process = RendererProcess::default();
        let client = RendererClient::new(gpu(), (0, 0), Arc::clone(&process), None);
        client.present_displays(Some(Arc::new(ToWindows {
            shows: Arc::clone(shows),
            router: Arc::clone(&self.router),
        })))?;
        client.follow_guest(Some(kernel.to_owned()));
        let state = self.state.clone();
        let launcher = ProgramLauncher::new(
            program.with_file_name(RENDERER),
            process,
            Ways {
                listen: Box::new(move || listen(&state)),
                adopt: None,
            },
        );
        Ok((client, Box::new(launcher)))
    }
}

/// Listens for the next renderer that is started.
fn listen(state: &Path) -> Result<(Box<dyn Listener>, String), String> {
    static STARTS: AtomicU64 = AtomicU64::new(0);
    let place = names::renderer(state, STARTS.fetch_add(1, Ordering::Relaxed));
    let listener = channels::bind(&place, Carries::Frames, Caller::User)?;
    Ok((Box::new(listener), place))
}

/// The GPU that drives the primary monitor, where the windows' textures are made too.
fn gpu() -> GpuRequest {
    let sources = display_sources().unwrap_or_default();
    choose(&RenderGpu::Display, &sources)
}

/// That GPU's number, for whoever makes the textures.
pub fn textures_on() -> Option<[u8; 8]> {
    match gpu() {
        GpuRequest::Luid(Luid(number)) => Some(number),
        _ => None,
    }
}
