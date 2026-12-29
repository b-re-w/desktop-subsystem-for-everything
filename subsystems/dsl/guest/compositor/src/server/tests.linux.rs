//! What an app is told, by an app that the test plays on a connection of its own.

use std::fs::File;
use std::os::fd::{AsFd, FromRawFd};
use std::os::unix::net::UnixStream;

use wayland_client::protocol::{
    wl_buffer, wl_callback, wl_compositor, wl_registry, wl_shm, wl_shm_pool, wl_surface,
};
use wayland_client::{Connection, Dispatch, EventQueue, Proxy, QueueHandle};
use wayland_protocols::xdg::shell::client::{xdg_surface, xdg_toplevel, xdg_wm_base};

use dsx_protocol::control;

use super::*;

/// An app with one window.
#[derive(Default)]
struct App {
    compositor: Option<wl_compositor::WlCompositor>,
    shell: Option<xdg_wm_base::XdgWmBase>,
    shm: Option<wl_shm::WlShm>,
    /// What the window was told to be, before what it was told next.
    states: Option<Vec<u32>>,
    configured: bool,
    /// How often it was told to draw its next frame.
    called: u32,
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
            } else if interface == wl_shm::WlShm::interface().name {
                app.shm = Some(registry.bind(name, 1, queue, ()));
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
        window: &xdg_surface::XdgSurface,
        event: xdg_surface::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<App>,
    ) {
        if let xdg_surface::Event::Configure { serial } = event {
            window.ack_configure(serial);
            app.configured = true;
        }
    }
}

impl Dispatch<wl_callback::WlCallback, ()> for App {
    fn event(
        app: &mut App,
        _: &wl_callback::WlCallback,
        event: wl_callback::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<App>,
    ) {
        app.called += u32::from(matches!(event, wl_callback::Event::Done { .. }));
    }
}

wayland_client::delegate_noop!(App: ignore wl_compositor::WlCompositor);
wayland_client::delegate_noop!(App: ignore wl_surface::WlSurface);
wayland_client::delegate_noop!(App: ignore xdg_wm_base::XdgWmBase);
wayland_client::delegate_noop!(App: ignore wl_shm::WlShm);
wayland_client::delegate_noop!(App: ignore wl_shm_pool::WlShmPool);
wayland_client::delegate_noop!(App: ignore wl_buffer::WlBuffer);

/// An app on the connection `stream`, whose new window was told what it is.
fn opened(stream: UnixStream) -> (EventQueue<App>, App, wl_surface::WlSurface) {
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
    (events, app, surface)
}

/// Serves `app` until it is done, and gives what it saw. The host said `told` before; no host answers
/// meanwhile, and nothing here waits for one.
fn serve<T: Send + 'static>(
    told: Vec<Body>,
    app: impl FnOnce(UnixStream) -> T + Send + 'static,
) -> T {
    /// Far more than it takes, for a test that fails and does not stand still.
    const MOST: Duration = Duration::from_secs(20);
    let mut events: EventLoop<'static, State> = EventLoop::try_new().unwrap();
    let mut display: Display<State> = Display::new().unwrap();
    let mut state = State::new(&events, &display, link::Link::default()).unwrap();
    for body in told {
        state.message(body);
    }
    let (own, theirs) = UnixStream::pair().unwrap();
    let data = Arc::new(AppClient {
        compositor: CompositorClientState::default(),
        connected: Arc::new(AtomicUsize::new(1)),
    });
    let connected = Arc::clone(&data.connected);
    display.handle().insert_client(own, data).unwrap();
    let ready = display.backend().poll_fd().try_clone_to_owned().unwrap();
    let mode = smithay::reexports::calloop::Mode::Level;
    (events.handle())
        .insert_source(Generic::new(ready, Interest::READ, mode), |_, _, _| {
            Ok(PostAction::Continue)
        })
        .unwrap();
    // The app's connection ends with its thread.
    let app = std::thread::spawn(move || app(theirs));
    let end = Instant::now() + MOST;
    while connected.load(Ordering::Relaxed) > 0 {
        let left = end.checked_duration_since(Instant::now());
        let left = left.expect("the app still waits for the compositor");
        events.dispatch(Some(left), &mut state).unwrap();
        display.dispatch_clients(&mut state).unwrap();
        display.flush_clients().unwrap();
    }
    app.join().unwrap()
}

/// GTK leaves the corners of a window clear that is not said to be in a frame, and they are black on
/// the host. An app that hangs after its first frame never draws another, so the first has to be right.
#[test]
fn l_fr4_an_app_fills_its_window_to_the_corners_from_its_first_frame_on() {
    let told = serve(Vec::new(), |stream| opened(stream).1.states.unwrap());
    for side in [
        xdg_toplevel::State::TiledLeft,
        xdg_toplevel::State::TiledRight,
        xdg_toplevel::State::TiledTop,
        xdg_toplevel::State::TiledBottom,
    ] {
        assert!(told.contains(&(side as u32)), "{side:?} is not in {told:?}");
    }
}

/// Draws `count` frames, each once the one before is shown, and says how long that took.
fn draw(stream: UnixStream, count: u32) -> Duration {
    const SIDE: i32 = 8;
    let (mut events, mut app, surface) = opened(stream);
    let queue = events.handle();
    // SAFETY: a string that ends with a zero; the descriptor is this function's own.
    let memory = unsafe {
        let memory = libc::memfd_create(c"frame".as_ptr(), libc::MFD_CLOEXEC);
        assert!(memory >= 0);
        File::from_raw_fd(memory)
    };
    let bytes = SIDE * SIDE * 4;
    memory.set_len(bytes as u64).unwrap();
    let pool = (app.shm.as_ref().unwrap()).create_pool(memory.as_fd(), bytes, &queue, ());
    let format = wl_shm::Format::Argb8888;
    let buffer = pool.create_buffer(0, SIDE, SIDE, SIDE * 4, format, &queue, ());
    let started = Instant::now();
    for frame in 1..=count {
        surface.frame(&queue, ());
        surface.attach(Some(&buffer), 0, 0);
        surface.damage_buffer(0, 0, SIDE, SIDE);
        surface.commit();
        while app.called < frame {
            events.blocking_dispatch(&mut app).unwrap();
        }
    }
    started.elapsed()
}

/// A window showed its first frame, was covered for more than six minutes and showed the next. The host
/// took the time between them for how often its screen refreshes, and no window of any app was told to
/// draw again for as long.
#[test]
fn l_fr4_apps_draw_on_after_one_window_showed_nothing_new_for_minutes() {
    let paused = Body::DisplayVsync(control::DisplayVsync {
        since_vblank_ns: 0,
        period_ns: 398_725_000_000,
    });
    let took = serve(vec![paused], |stream| draw(stream, 5));
    assert!(took < Duration::from_secs(5), "five frames took {took:?}");
}
