//! The renderers of what the distributions' apps draw with the GPU: a program of its own for each
//! kernel that has such apps ([`super::names::RENDERER`]), which runs while there is one and no longer.
//!
//! An app's connections come from the service ([`super::handed`]) and go on to its kernel's
//! renderer, which copies each frame into a picture of the app's window. The renderer numbers the
//! windows by itself, from a few ([`Tasks::renderer_displays`]): here is which window each is. How a
//! renderer is started, and how its frames come to the windows, is each host's ([`Starts`]).
//!
//! [`Tasks::renderer_displays`]: super::tasks::Tasks::renderer_displays

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;

use dsx_protocol::renderer::types::{envelope::Body, Start, Started};
use dsx_renderer::names::{use_names, Names};
use dsx_renderer::supervise::{
    spawn_supervisor_while, RendererHandler, RendererLauncher, RendererLink, RendererWanted,
};
use dsx_renderer::GraphicsStreamKind;
use dsx_transport::Stop;

use super::tasks::RendererDisplay;

#[cfg_attr(windows, path = "renderers.mingw.rs")]
#[cfg_attr(target_os = "macos", path = "renderers.macos.rs")]
mod host;

pub use host::*;

static NAMES: Names = Names { program: "dsl-gfx" };

/// The windows by the numbers a renderer has for them: the display each is known by here.
#[derive(Default)]
pub struct Shows(Mutex<HashMap<u32, u32>>);

impl Shows {
    fn all(&self) -> MutexGuard<'_, HashMap<u32, u32>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn display(&self, own: u32) -> Option<u32> {
        self.all().get(&own).copied()
    }

    /// The renderer's number of the window of `display`.
    fn own(&self, display: u32) -> Option<u32> {
        let all = self.all();
        let own = all.iter().find(|(_, shown)| **shown == display);
        own.map(|(own, _)| *own)
    }
}

/// The window manager's side of one renderer.
pub trait Client: RendererHandler + RendererWanted + 'static {
    /// A connection of the guest's, as this host has one.
    type Stream;

    /// Whether a renderer that started so has a GPU to draw with.
    fn draws(started: &Started) -> bool;
    fn stream_came(&self, kind: GraphicsStreamKind, stream: Self::Stream);
    /// None can run: whoever waits for one hears so by the end of its connection.
    fn forget_streams(&self);
    /// The renderer lets go of the pictures it has of its display `own`.
    fn forget_display(&self, own: u32);
    /// The frames of `own` start so many rows below the top of its pictures.
    fn set_display_top(&self, own: u32, rows: u32);
}

/// How a renderer is started, and its frames come to the windows that `shows` says.
pub trait Starts {
    type Client: Client;

    #[allow(clippy::type_complexity)]
    fn start(
        &self,
        kernel: &str,
        shows: &Arc<Shows>,
    ) -> Result<(Arc<Self::Client>, Box<dyn RendererLauncher>), String>;
}

/// Told when a program that a renderer draws for may be gone.
pub type Changed = Arc<dyn Fn() + Send + Sync>;

/// The client, for the one that starts the renderer. When none can be started the apps are told by
/// the end of their connections, and draw without a GPU.
struct OrNone<C> {
    client: Arc<C>,
    /// Set once a renderer said that this computer has no Vulkan it can use.
    none: Arc<AtomicBool>,
    changed: Changed,
}

impl<C: Client> RendererHandler for OrNone<C> {
    fn start(&self) -> Start {
        self.client.start()
    }
    fn connected(&self, started: &Started, link: &RendererLink) {
        if !C::draws(started) {
            // Before it is given any: it would answer nothing on them.
            self.none.store(true, Ordering::Relaxed);
            self.client.forget_streams();
            (self.changed)();
        }
        self.client.connected(started, link);
    }
    fn message(&self, body: Body, link: &RendererLink) {
        let ended = matches!(body, Body::GuestStreamEnded(_));
        self.client.message(body, link);
        if ended {
            (self.changed)();
        }
    }
    fn disconnected(&self) {
        self.client.disconnected();
        (self.changed)();
    }
    fn log(&self, line: &str) {
        self.client.log(line);
    }
    fn start_failed(&self) {
        self.client.start_failed();
        self.client.forget_streams();
        (self.changed)();
    }
}

/// One kernel's renderer, whether it runs now or not.
struct Renderer<C> {
    client: Arc<C>,
    none: Arc<AtomicBool>,
    shows: Arc<Shows>,
    stop: Stop,
    supervisor: Option<JoinHandle<()>>,
}

impl<C> Drop for Renderer<C> {
    fn drop(&mut self) {
        self.stop.stop();
        if let Some(supervisor) = self.supervisor.take() {
            let _ = supervisor.join();
        }
    }
}

/// The renderers, by the kernel each draws for.
pub struct Renderers<S: Starts> {
    starts: S,
    changed: Changed,
    by_kernel: HashMap<String, Renderer<S::Client>>,
}

impl<S: Starts> Renderers<S> {
    pub fn new(starts: S, changed: Changed) -> Renderers<S> {
        use_names(&NAMES);
        Renderers {
            starts,
            changed,
            by_kernel: HashMap::new(),
        }
    }

    fn made(&self, kernel: &str) -> Result<Renderer<S::Client>, String> {
        let shows = Arc::<Shows>::default();
        let (client, launcher) = self.starts.start(kernel, &shows)?;
        let stop = Stop::new();
        let none = Arc::<AtomicBool>::default();
        let supervisor = spawn_supervisor_while(
            launcher,
            Arc::new(OrNone {
                client: Arc::clone(&client),
                none: Arc::clone(&none),
                changed: Arc::clone(&self.changed),
            }),
            concat!("dsl-wm ", env!("CARGO_PKG_VERSION")).to_owned(),
            stop.clone(),
            Arc::clone(&client) as _,
        )
        .map_err(|why| why.to_string())?;
        Ok(Renderer {
            client,
            none,
            shows,
            stop,
            supervisor: Some(supervisor),
        })
    }

    /// A program on `kernel`, or the kernel itself, connected for `kind`.
    pub fn stream_came(
        &mut self,
        kernel: &str,
        kind: GraphicsStreamKind,
        stream: <S::Client as Client>::Stream,
    ) -> Result<(), String> {
        if !self.by_kernel.contains_key(kernel) {
            let made = self.made(kernel)?;
            self.by_kernel.insert(kernel.to_owned(), made);
        }
        let renderer = self.by_kernel.get(kernel);
        // Where there is no Vulkan the connection ends here, and the app looks for another way to draw.
        if let Some(renderer) = renderer.filter(|one| !one.none.load(Ordering::Relaxed)) {
            renderer.client.stream_came(kind, stream);
        }
        Ok(())
    }

    /// Whether any kernel has an app that draws with the GPU.
    pub fn are_used(&self) -> bool {
        (self.by_kernel.values()).any(|renderer| renderer.client.wanted())
    }

    /// The window of `display` is no more.
    pub fn forget(&self, display: u32) {
        self.let_go(display);
        for renderer in self.by_kernel.values() {
            renderer.shows.all().retain(|_, shown| *shown != display);
        }
    }

    /// The window of `display` has no pictures now, as one that is minimized on a Mac.
    pub fn let_go(&self, display: u32) {
        for renderer in self.by_kernel.values() {
            if let Some(own) = renderer.shows.own(display) {
                renderer.client.forget_display(own);
            }
        }
    }

    /// The windows there are now, and the host's title bars over them.
    pub fn windows<'a>(&self, all: impl Iterator<Item = RendererDisplay<'a>>) {
        let mut now: HashMap<&str, Vec<RendererDisplay<'a>>> = HashMap::new();
        for one in all {
            now.entry(one.kernel).or_default().push(one);
        }
        for (kernel, renderer) in &self.by_kernel {
            let its = now.get(kernel.as_str()).map_or(&[][..], Vec::as_slice);
            let shows: HashMap<u32, u32> = its.iter().map(|one| (one.own, one.display)).collect();
            let before = std::mem::replace(&mut *renderer.shows.all(), shows.clone());
            // A number that is another window's now begins anew.
            for (own, display) in before {
                if shows.get(&own) != Some(&display) {
                    renderer.client.forget_display(own);
                }
            }
            for one in its {
                renderer.client.set_display_top(one.own, one.band);
            }
        }
    }
}
