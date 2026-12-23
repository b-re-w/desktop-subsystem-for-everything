//! One window of the host for each window of the distributions' apps, with input, the clipboard
//! and the input method.
//!
//! A compositor in each distribution hands its apps' windows over a connection of its own
//! ([`guests`]), and this side makes them windows of the host's desktop. On a Linux host the
//! apps' GPU buffers come beside it as they are ([`buffers`]) and go to the host's Wayland.

#[cfg(target_os = "linux")]
#[path = "windows/buffers.linux.rs"]
pub mod buffers;
pub mod clips;
#[cfg(target_os = "linux")]
#[path = "windows/desktop.linux.rs"]
mod desktop;
pub mod guests;
pub mod names;

#[cfg(target_os = "linux")]
pub use host::Windows;

#[cfg(target_os = "linux")]
mod host {
    use std::path::PathBuf;
    use std::sync::{mpsc, Arc, Mutex};

    use dsx_process::link_listener::{Carries, LinkListener};
    use dsx_transport::Stop;

    use super::buffers::{self, Buffers};
    use super::desktop::{door, Desktop, Door, Event};
    use super::guests;
    use crate::parts::Part;

    /// The name the guest reaches the windows by: `/dev/host-dsl-windows`.
    const LINK: &str = "dsl-windows";

    /// The part of the service that shows the guests' windows.
    #[derive(Default)]
    pub struct Windows {
        shown: Mutex<Option<Shown>>,
    }

    /// What runs while the guest does.
    struct Shown {
        stop: Stop,
        door: Door,
        _buffers: Buffers,
        links: Vec<(String, String)>,
    }

    impl Drop for Shown {
        fn drop(&mut self) {
            self.stop.stop();
            self.door.send(Event::End);
        }
    }

    impl Windows {
        pub fn new() -> Windows {
            Windows::default()
        }
    }

    /// A socket of this process's for `link`, where only the user reaches it.
    fn place(link: &str) -> PathBuf {
        std::env::var_os("XDG_RUNTIME_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(std::env::temp_dir)
            .join(format!("{link}-{}", std::process::id()))
    }

    fn show() -> Result<Shown, String> {
        let said = |what: &str, error: &dyn std::fmt::Display| format!("{what}: {error}");
        let (door, inside) = door().map_err(|e| said("no way into the desktop", &e))?;
        let (connected, connects) = mpsc::channel();
        let own = door.clone();
        std::thread::Builder::new()
            .name("dsl-desktop".into())
            .spawn(move || {
                let desktop = match Desktop::connect(own) {
                    Ok(desktop) => desktop,
                    Err(error) => {
                        let _ = connected.send(Err(error));
                        return;
                    }
                };
                let _ = connected.send(Ok(()));
                if let Err(error) = desktop.run(&inside) {
                    eprintln!("dsl-hostd: {error}");
                }
            })
            .map_err(|e| said("the windows' thread does not start", &e))?;
        connects
            .recv()
            .map_err(|e| said("the windows' thread ended", &e))??;

        let taken = Buffers::bind(&place(buffers::LINK))
            .map_err(|e| said("no socket for the apps' pictures", &e))?;
        taken
            .serve(Arc::new(door.clone()))
            .map_err(|e| said("the apps' pictures are not taken", &e))?;
        let at = |link: &str| (link.to_owned(), place(link).display().to_string());
        let links = vec![at(LINK), at(buffers::LINK)];
        let mut listener = LinkListener::bind(&links[0].1, Carries::Frames)
            .map_err(|e| said("no socket for the apps' windows", &e))?;
        let stop = Stop::new();
        let (stopped, hears) = (stop.clone(), door.clone());
        std::thread::Builder::new()
            .name("dsl-windows".into())
            .spawn(move || {
                let hears: Arc<dyn guests::Hears> = Arc::new(hears);
                guests::serve(&mut listener, &stopped, &hears);
            })
            .map_err(|e| said("the apps' windows are not served", &e))?;
        Ok(Shown {
            stop,
            door,
            _buffers: taken,
            links,
        })
    }

    impl Part for Windows {
        fn name(&self) -> &'static str {
            "windows"
        }

        fn links(&self) -> Vec<(String, String)> {
            let mut shown = self
                .shown
                .lock()
                .unwrap_or_else(|broken| broken.into_inner());
            if shown.is_none() {
                match show() {
                    Ok(now) => *shown = Some(now),
                    // The rest of DSL works without a desktop, as on a server.
                    Err(why) => eprintln!("dsl-hostd: the apps have no windows: {why}"),
                }
            }
            shown
                .as_ref()
                .map(|shown| shown.links.clone())
                .unwrap_or_default()
        }

        fn stopped(&mut self) {
            *self
                .shown
                .lock()
                .unwrap_or_else(|broken| broken.into_inner()) = None;
        }
    }
}
