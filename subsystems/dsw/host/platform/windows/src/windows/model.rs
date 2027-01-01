//! What DSW says of its guest's windows and apps to the shared window layer.

use dsx_base::sandbox::app_name;
use dsx_window::compositor::display_model::DisplayModel;
use dsx_window::compositor::window_menu::{GuestItem, GuestMenu};
use dsx_window::guest_model::{AppModel, GuestModel};
use dsx_window::guest_tasks::{self, Guests, BASE};
use dsx_window::key_map::KeyMapModel;

/// What the host's names of the guest's apps begin with.
const PREFIX: &str = "dsw.";
/// The most letters of a program's own name in it.
const LONGEST: usize = 64;

pub const GUEST: GuestModel = GuestModel {
    name: "DSW's guest",
    product: "DSW",
    // Nothing that the guest's system says of itself is shown.
    system_app: "",
    display: DisplayModel {
        base_density: BASE,
        density_per_scale: BASE,
        density_at_base_dpi: BASE,
        min_client_dp: 1,
        day_background: 0xFFFF_FFFF,
        night_background: 0xFF20_2020,
        icon_dp: 96,
        // The guest draws the whole of its windows, title bars and all.
        app_drawn_band_dp: [0, 0],
    },
    apps: AppModel {
        is_package: is_app,
        system_scaled_by_default: &[],
        title_bar_contract_by_default: &[],
        desktop_caption_apps: &[],
        below_title_bar_by_default: &[],
        forced_density: false,
    },
    follows_windows: true,
    fractional_scales: true,
    apps_own_buffers: true,
    gives_icons: true,
    types_itself: true,
    apps_decide_to_close: true,
    menu: GuestMenu {
        items: &[GuestItem::Screenshot],
        key_map: false,
    },
};

/// The guest's apps take the keyboard themselves, so no key is mapped to a touch.
pub static KEY_MAPS: KeyMapModel = KeyMapModel {
    guest: &GUEST,
    format: "DSW key map",
    product: "DSW",
    key_command: "dsw",
};

fn is_letter(byte: u8) -> bool {
    byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_' || byte == b'-'
}

fn is_app(name: &str) -> bool {
    name.strip_prefix(PREFIX).is_some_and(|own| {
        !own.is_empty() && own.len() <= LONGEST + 9 && own.bytes().all(is_letter)
    })
}

/// The name of the file of the program at `path`, without its ending.
fn file_name(path: &str) -> &str {
    let name = path.rsplit_once('\\').map_or(path, |(_, name)| name);
    match name.rsplit_once('.') {
        Some((name, ending)) if !name.is_empty() && ending.eq_ignore_ascii_case("exe") => name,
        _ => name,
    }
}

/// The one guest there is.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Apps;

impl Guests for Apps {
    fn model() -> &'static GuestModel {
        &GUEST
    }

    /// The guest calls an app by its program's path, which no file here can be called by. Programs of one name that are in
    /// two folders are two apps.
    fn package(_: &str, app: &str) -> String {
        let app = app.to_lowercase();
        let own = file_name(&app).bytes();
        let own: String = own
            .map(|byte| if is_letter(byte) { byte } else { b'-' })
            .take(LONGEST)
            .map(char::from)
            .collect();
        // FNV-1a: it only tells a few names apart.
        let sum = app.bytes().fold(0x811C_9DC5_u32, |sum, byte| {
            (sum ^ u32::from(byte)).wrapping_mul(0x0100_0193)
        });
        format!("{PREFIX}{own}-{sum:08x}")
    }

    fn called(app: &str) -> String {
        file_name(app).to_owned()
    }

    fn shown(name: &str) -> String {
        // The guest is of the kind that this host is.
        app_name(name, true)
    }

    fn follows_scale() -> bool {
        // Windows draws at one scale for all of a session's one screen.
        false
    }

    fn kernel_of(guest: &str) -> &str {
        guest
    }
}

pub type App = guest_tasks::App<Apps>;
pub type Do = guest_tasks::Do<Apps>;
pub type Tasks = guest_tasks::Tasks<Apps>;

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    use dsx_guest_windows::types::envelope::Body;
    use dsx_guest_windows::types::window_call::Call;
    use dsx_guest_windows::types::{WindowCall as Asked, WindowUpdated};
    use dsx_protocol::control::{Rect, TaskUpdated};
    use dsx_window::tasks::TaskRequest;
    use dsx_window::window_words::{WindowCall, WindowWord};

    #[test]
    fn w_fr5_a_window_of_another_scale_is_shown_at_that_of_its_monitor_and_keeps_its_own_size() {
        use dsx_window::tasks::TaskEvent;
        use dsx_window::window_words::WindowPlace;
        let mut tasks = Tasks::default();
        tasks.guest_up(1, "", Instant::now());
        let bounds = Rect {
            right: 400,
            bottom: 300,
            ..Rect::default()
        };
        let done = tasks.said(
            1,
            Body::WindowUpdated(WindowUpdated {
                window: Some(TaskUpdated {
                    task_id: 7,
                    bounds: Some(bounds),
                    density_dpi: 192,
                    ..TaskUpdated::default()
                }),
                app_draws_frame: true,
                ..WindowUpdated::default()
            }),
        );
        let shown = done.unwrap().into_iter().find_map(|one| match one {
            Do::Change(TaskEvent::Updated(task)) => Some(task),
            _ => None,
        });
        let shown = shown.unwrap();
        // So the core shows it scaled where the monitor has another scale.
        assert!(shown.density_dpi == 192 && !shown.handles_density_change);
        tasks.listed(&[shown.task_id]);
        // Maximized on a monitor of 100%, it has as many pixels there as half of them here.
        let placed = TaskRequest::WindowPlaced {
            task_id: shown.task_id,
            place: WindowPlace {
                width: 1920,
                height: 1032,
                maximized: true,
                ..WindowPlace::default()
            },
        };
        let done = tasks.requests(vec![placed], Instant::now());
        let [Do::Tell(1, Body::WindowConfigure(now))] = &done[..] else {
            panic!("{done:?}");
        };
        assert!(now.maximized && now.keeps_size);
    }

    #[test]
    fn w_fr5_a_window_that_its_app_brings_back_comes_back_here_and_one_that_is_seen_stays() {
        let mut tasks = Tasks::default();
        tasks.guest_up(1, "", Instant::now());
        let bounds = Rect {
            right: 400,
            bottom: 300,
            ..Rect::default()
        };
        tasks.said(
            1,
            Body::WindowUpdated(WindowUpdated {
                window: Some(TaskUpdated {
                    task_id: 7,
                    bounds: Some(bounds),
                    density_dpi: 96,
                    ..TaskUpdated::default()
                }),
                app_draws_frame: true,
                ..WindowUpdated::default()
            }),
        );
        let number = tasks.number(1, 7).unwrap();
        tasks.listed(&[number]);
        let back = || {
            let call = Some(Call::Minimize(false));
            Body::WindowCall(Asked { window_id: 7, call })
        };
        assert_eq!(tasks.said(1, back()), Some(Vec::new()));
        let hidden = TaskRequest::TasksShown {
            task_ids: Vec::new(),
        };
        tasks.requests(vec![hidden], Instant::now());
        let comes = Do::Word(number, WindowWord::Call(WindowCall::Activate));
        assert_eq!(tasks.said(1, back()), Some(vec![comes]));
    }

    #[test]
    fn w_fr5_an_app_has_a_name_that_a_file_can_have_and_says_that_it_is_in_a_sandbox() {
        let of = |app: &str| Apps::package("", app);
        let notepad = of(r"C:\Windows\System32\notepad.exe");
        assert!(notepad.starts_with("dsw.notepad-"), "{notepad}");
        assert_eq!(notepad, of(r"C:\WINDOWS\system32\NOTEPAD.EXE"));
        assert_ne!(notepad, of(r"C:\Other\notepad.exe"));
        for app in ["", "app", r"C:\a\메모 장.exe", r"..\..\x", &"a".repeat(500)] {
            let name = of(app);
            assert!(GUEST.apps.is_valid_package(&name), "{name}");
        }
        for wrong in ["dsw.", "notepad", r"dsw.a\b", "dsw.a b", "dsw.A"] {
            assert!(!is_app(wrong), "{wrong}");
        }
        assert_eq!(Apps::called(r"C:\Windows\System32\notepad.exe"), "notepad");
        assert_eq!(Apps::shown("notepad"), "notepad (Sandbox)");
    }
}
