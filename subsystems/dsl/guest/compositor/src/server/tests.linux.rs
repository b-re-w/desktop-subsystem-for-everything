//! What an app is told, by an app that the test plays on a connection of its own.

use std::os::unix::net::UnixStream;

use wayland_client::protocol::{wl_compositor, wl_registry, wl_surface};
use wayland_client::{Connection, Dispatch, Proxy, QueueHandle};
use wayland_protocols::xdg::shell::client::{xdg_surface, xdg_toplevel, xdg_wm_base};

use super::*;

/// An app with one window, which draws nothing before it is told what the window is.
#[derive(Default)]
struct App {
    compositor: Option<wl_compositor::WlCompositor>,
    shell: Option<xdg_wm_base::XdgWmBase>,
    /// What the window was told to be, before what it was told next.
    states: Option<Vec<u32>>,
    configured: bool,
}

impl Dispatch<wl_registry::WlRegistry, ()> for App {
    fn event(
        app: &mut App,
        registry: &wl_registry::WlRegistry,
        event: wl_registry::Event,
        _: &(),
        _: &Connection,
        queue: &QueueHandle<App>,
    ) {
        if let wl_registry::Event::Global {
            name, interface, ..
        } = event
        {
            if interface == wl_compositor::WlCompositor::interface().name {
                app.compositor = Some(registry.bind(name, 4, queue, ()));
            } else if interface == xdg_wm_base::XdgWmBase::interface().name {
                app.shell = Some(registry.bind(name, 2, queue, ()));
            }
        }
    }
}

impl Dispatch<xdg_toplevel::XdgToplevel, ()> for App {
    fn event(
        app: &mut App,
        _: &xdg_toplevel::XdgToplevel,
        event: xdg_toplevel::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<App>,
    ) {
        if let xdg_toplevel::Event::Configure { states, .. } = event {
            let states = states.chunks_exact(4);
            let states = states.map(|state| u32::from_ne_bytes(state.try_into().unwrap()));
            app.states.get_or_insert(states.collect());
        }
    }
}

impl Dispatch<xdg_surface::XdgSurface, ()> for App {
    fn event(
        app: &mut App,
        _: &xdg_surface::XdgSurface,
        event: xdg_surface::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<App>,
    ) {
        app.configured |= matches!(event, xdg_surface::Event::Configure { .. });
    }
}

wayland_client::delegate_noop!(App: ignore wl_compositor::WlCompositor);
wayland_client::delegate_noop!(App: ignore wl_surface::WlSurface);
wayland_client::delegate_noop!(App: ignore xdg_wm_base::XdgWmBase);

/// What a new window of an app is told before the app draws its first frame.
fn first_states(stream: UnixStream) -> Vec<u32> {
    let connection = Connection::from_socket(stream).unwrap();
    let mut events = connection.new_event_queue::<App>();
    let queue = events.handle();
    let mut app = App::default();
    connection.display().get_registry(&queue, ());
    events.roundtrip(&mut app).unwrap();
    let surface = (app.compositor.as_ref().unwrap()).create_surface(&queue, ());
    let shell = app.shell.clone().unwrap();
    let window = shell.get_xdg_surface(&surface, &queue, ());
    window.get_toplevel(&queue, ());
    surface.commit();
    while !app.configured {
        events.blocking_dispatch(&mut app).unwrap();
    }
    app.states.unwrap()
}

/// GTK leaves the corners of a window clear that is not said to be in a frame, and they are black on
/// the host. An app that hangs after its first frame never draws another, so the first has to be right.
#[test]
fn l_fr4_an_app_fills_its_window_to_the_corners_from_its_first_frame_on() {
    let mut events: EventLoop<'static, State> = EventLoop::try_new().unwrap();
    let mut display: Display<State> = Display::new().unwrap();
    // No host answers: what an app is told first does not wait for one.
    let mut state = State::new(&events, &display, link::Link::default()).unwrap();
    let (own, app) = UnixStream::pair().unwrap();
    let data = Arc::new(AppClient {
        compositor: CompositorClientState::default(),
        connected: Arc::new(AtomicUsize::new(1)),
    });
    let connected = Arc::clone(&data.connected);
    display.handle().insert_client(own, data).unwrap();
    let ready = display.backend().poll_fd().try_clone_to_owned().unwrap();
    let app = std::thread::spawn(move || first_states(app));
    // The app's connection ends with its thread.
    events
        .handle()
        .insert_source(
            Generic::new(ready, Interest::READ, calloop_mode()),
            |_, _, _| Ok(PostAction::Continue),
        )
        .unwrap();
    while connected.load(Ordering::Relaxed) > 0 {
        events.dispatch(None, &mut state).unwrap();
        display.dispatch_clients(&mut state).unwrap();
        display.flush_clients().unwrap();
    }

    let told = app.join().unwrap();
    for side in [
        xdg_toplevel::State::TiledLeft,
        xdg_toplevel::State::TiledRight,
        xdg_toplevel::State::TiledTop,
        xdg_toplevel::State::TiledBottom,
    ] {
        assert!(told.contains(&(side as u32)), "{side:?} is not in {told:?}");
    }
}

fn calloop_mode() -> smithay::reexports::calloop::Mode {
    smithay::reexports::calloop::Mode::Level
}
