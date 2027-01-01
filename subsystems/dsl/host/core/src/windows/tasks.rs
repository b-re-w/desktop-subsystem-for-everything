//! What DSL says of its guests' windows to the shared window code ([`guest_tasks`]), which keeps which
//! window is which, and where.
//!
//! [`guest_tasks`]: dsx_window::guest_tasks

use dsl_integration_protocol::desktop_id;
use dsx_base::sandbox::app_name;
use dsx_window::compositor::display_model::DisplayModel;
use dsx_window::compositor::window_menu::{GuestItem, GuestMenu};
use dsx_window::guest_model::{AppModel, GuestModel};
use dsx_window::guest_tasks::{self, Guests, BASE};
use dsx_window::key_map::KeyMapModel;

use crate::integration::is_sandbox;
use crate::systems::kernel_of;

/// What a Linux distribution gives the window code: its scale, and that its apps are desktop apps,
/// which follow their windows, type by the keyboard's layout and decide whether they close.
pub const GUEST: GuestModel = GuestModel {
    name: "Linux",
    product: "Desktop Subsystem for Linux",
    // No distribution has an app that speaks for the system.
    system_app: "",
    display: DisplayModel {
        base_density: BASE,
        density_per_scale: BASE,
        density_at_base_dpi: BASE,
        // An app says the least size of its window itself.
        min_client_dp: 1,
        day_background: 0xFFFF_FFFF,
        night_background: 0xFF20_2124,
        icon_dp: 96,
        // No app draws in the host's band: it draws the whole title bar or none.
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
        items: &[GuestItem::FullScreen, GuestItem::Screenshot],
        key_map: false,
    },
};

/// Linux apps take the keyboard themselves, so no key is mapped to a touch.
pub static KEY_MAPS: KeyMapModel = KeyMapModel {
    guest: &GUEST,
    format: "DSL key map",
    product: "DSL",
    key_command: "dsl",
};

/// Whether `name` is one of [`desktop_id`]'s.
fn is_app(name: &str) -> bool {
    name.len() <= 128
        && name.starts_with(dsl_integration_protocol::DESKTOP_PREFIX)
        && name.split('.').count() >= 3
        && name.split('.').all(|part| {
            !part.is_empty() && part.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
        })
}

/// The distributions, each by its name.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Distributions;

impl Guests for Distributions {
    fn model() -> &'static GuestModel {
        &GUEST
    }
    fn package(guest: &str, app: &str) -> String {
        desktop_id(guest, app)
    }
    fn called(app: &str) -> String {
        app.to_owned()
    }
    fn shown(name: &str) -> String {
        app_name(name, is_sandbox())
    }
    fn follows_scale() -> bool {
        true
    }
    fn kernel_of(guest: &str) -> &str {
        kernel_of(guest)
    }
}

pub type App = guest_tasks::App<Distributions>;
pub type Do = guest_tasks::Do<Distributions>;
pub type Tasks = guest_tasks::Tasks<Distributions>;

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    use dsx_guest_windows::types::envelope::Body;
    use dsx_guest_windows::types::{
        window_call::Call, AppDescribed, Edge, Monitors, Popup, WindowCall as Asked,
        WindowConfigure, WindowUpdated,
    };
    use dsx_protocol::control;
    use dsx_window::compositor::popup_place::{PopupPlace, PopupSide};
    use dsx_window::compositor::window_monitor::{DesktopMonitor, MonitorScreen};
    use dsx_window::guest_tasks::told_monitors;
    use dsx_window::ime::ImeEvent;
    use dsx_window::input::seat_keys::{SeatInput, SeatLayout};
    use dsx_window::input::{InputEvent, PointerAction, PointerEvent, PointerTool};
    use dsx_window::tasks::{
        Bounds, DensityCaption, Task, TaskEvent, TaskRequest, OVERLAY_ID_BASE,
    };
    use dsx_window::window_words::{WindowPlace, WindowWord};

    const GUEST_ID: u32 = 3;

    fn window(id: i32, (width, height): (i32, i32)) -> WindowUpdated {
        WindowUpdated {
            window: Some(control::TaskUpdated {
                task_id: id,
                bounds: Some(control::Rect {
                    left: 0,
                    top: 0,
                    right: width,
                    bottom: height,
                }),
                package_name: "org.gnome.TextEditor".into(),
                label: "Notes".into(),
                density_dpi: 96,
                ..Default::default()
            }),
            ..Default::default()
        }
    }

    fn started() -> Tasks {
        let mut tasks = Tasks::default();
        tasks.guest_up(GUEST_ID, "ubuntu", Instant::now());
        let bands = vec![DensityCaption {
            density_dpi: 96,
            height: 32,
            start_width: 0,
            end_width: 0,
            app_drawn_height: 0,
        }];
        tasks.requests(vec![TaskRequest::CaptionGeometry { bands }], Instant::now());
        tasks
    }

    #[test]
    fn l_fr4_a_window_that_draws_its_first_frame_says_nothing_new() {
        let mut tasks = started();
        let number = open(&mut tasks, window(7, (700, 500)));
        let frames = control::TaskFrames {
            task_id: 7,
            display_id: number as u32,
        };
        assert_eq!(say(&mut tasks, Body::WindowFrames(frames)), []);
    }

    fn say(tasks: &mut Tasks, body: Body) -> Vec<Do> {
        tasks.said(GUEST_ID, body).expect("it is about a window")
    }

    fn open(tasks: &mut Tasks, told: WindowUpdated) -> i32 {
        let done = say(tasks, Body::WindowUpdated(told));
        let number = done.iter().find_map(|done| match done {
            Do::Change(TaskEvent::Updated(task)) => Some(task.task_id),
            _ => None,
        });
        let number = number.expect("a window");
        tasks.listed(&[number]);
        number
    }

    fn task(done: &[Do]) -> &Task {
        (done.iter())
            .find_map(|done| match done {
                Do::Change(TaskEvent::Updated(task)) => Some(task),
                _ => None,
            })
            .expect("a task")
    }

    fn configured(done: &[Do]) -> Vec<&WindowConfigure> {
        (done.iter())
            .filter_map(|done| match done {
                Do::Tell(GUEST_ID, Body::WindowConfigure(told)) => Some(told),
                _ => None,
            })
            .collect()
    }

    fn asked(tasks: &mut Tasks, requests: Vec<TaskRequest>) -> Vec<Do> {
        tasks.requests(requests, Instant::now())
    }

    #[test]
    fn l_fr4_windows_on_one_kernel_share_the_renderers_numbers_and_other_kernels_have_their_own() {
        let mut tasks = started();
        tasks.guest_up(8, "ubuntu+zorin-18-core", Instant::now());
        tasks.guest_up(9, "debian", Instant::now());
        for (guest, id) in [(GUEST_ID, 1), (8, 1), (9, 1), (GUEST_ID, 2)] {
            tasks.said(guest, Body::WindowUpdated(window(id, (64, 48))));
        }
        let numbers = |tasks: &Tasks| {
            let mut all: Vec<_> = (tasks.renderer_displays())
                .map(|one| (one.kernel.to_owned(), one.own, one.band))
                .collect();
            all.sort();
            all
        };
        let on = |kernel: &str, own| (kernel.to_owned(), own, 32);
        let ubuntu = [1, 2, 3].map(|own| on("ubuntu", own));
        assert_eq!(numbers(&tasks)[0], on("debian", 1));
        assert_eq!(numbers(&tasks)[1..], ubuntu);
        // One that is free again is the next window's.
        tasks.guest_gone(8);
        tasks.said(GUEST_ID, Body::WindowUpdated(window(3, (64, 48))));
        assert_eq!(numbers(&tasks)[1..], ubuntu);
    }

    #[test]
    fn l_fr4_a_linux_window_is_one_window_and_is_drawn_once_it_is_there() {
        let mut tasks = started();
        let done = say(&mut tasks, Body::WindowUpdated(window(7, (640, 480))));
        let shown = task(&done);
        assert_eq!(shown.package_name, "dsl.ubuntu.org.gnome.TextEditor");
        // The host's title bar is above what the app draws.
        assert_eq!((shown.bounds.right, shown.bounds.bottom), (640, 480 + 32));
        assert!(shown.below_title_bar);
        let number = shown.task_id;
        assert!(configured(&done).is_empty(), "the guest waits for a window");
        assert!(tasks.listed(&[]).is_empty());

        let done = tasks.listed(&[number]);
        let [told] = configured(&done)[..] else {
            panic!("{done:?}");
        };
        assert_eq!((told.window_id, told.display_id), (7, number as u32));
        assert_eq!((told.width, told.height), (0, 0), "the app's own size");
        assert_eq!(told.scale_120, 120);
        assert_eq!(done[1], Do::Opened(number as u32));
        assert!(tasks.listed(&[number]).is_empty(), "once");

        let gone = Body::WindowRemoved(control::TaskRemoved { task_id: 7 });
        assert_eq!(
            say(&mut tasks, gone),
            [
                Do::Change(TaskEvent::Removed { task_id: number }),
                Do::Ended(number as u32)
            ]
        );
    }

    #[test]
    fn l_fr4_an_apps_picture_that_comes_alone_leaves_its_name() {
        let mut tasks = started();
        let mut describe = |name: &str, icon: &'static [u8]| {
            let told = AppDescribed {
                app_id: "org.example.Paint".into(),
                name: name.into(),
                icon_png: icon.into(),
            };
            match tasks
                .said(GUEST_ID, Body::AppDescribed(told))
                .unwrap()
                .pop()
            {
                Some(Do::Change(TaskEvent::App(app))) => Some((app.name, app.icon_png)),
                _ => None,
            }
        };
        let (name, _) = describe("Paint", b"").unwrap();
        assert_eq!(describe("", b"new"), Some((name.clone(), b"new".to_vec())));
        let (other, icon) = describe("Paint 2", b"").unwrap();
        assert!(other != name && icon == b"new");
    }

    #[test]
    fn l_fr4_two_distributions_may_use_the_same_numbers() {
        let mut tasks = started();
        tasks.guest_up(9, "mint", Instant::now());
        let ours = open(&mut tasks, window(1, (100, 100)));
        let done = tasks.said(9, Body::WindowUpdated(window(1, (100, 100))));
        let done = done.unwrap();
        let theirs = task(&done);
        assert_ne!(theirs.task_id, ours);
        assert_eq!(theirs.package_name, "dsl.mint.org.gnome.TextEditor");
        assert_eq!(tasks.whose(ours as u32), Some(GUEST_ID));
        // The end of one takes its own windows only.
        let gone = tasks.guest_gone(9);
        assert_eq!(gone.len(), 2);
        assert_eq!(tasks.whose(ours as u32), Some(GUEST_ID));
    }

    #[test]
    fn l_fr4_an_app_with_its_own_title_bar_has_the_whole_window() {
        let mut tasks = started();
        let mut told = window(1, (640, 480));
        told.app_draws_frame = true;
        told.maximize_button = Some(control::Rect {
            left: 560,
            top: 0,
            right: 600,
            bottom: 40,
        });
        let done = say(&mut tasks, Body::WindowUpdated(told));
        let number = task(&done).task_id;
        assert_eq!(task(&done).bounds.bottom, 480);
        assert!(!task(&done).below_title_bar);
        let button = Bounds {
            left: 560,
            top: 0,
            right: 600,
            bottom: 40,
        };
        // The word comes before the window, which is made with it.
        assert!(matches!(&done[0],
            Do::Word(of, WindowWord::OwnFrame(Some(frame)))
                if *of == number && frame.maximize == Some(button)));
        assert_eq!(tasks.place(number), Some((GUEST_ID, 1, 0)));
    }

    #[test]
    fn x_fr9_a_new_size_is_the_apps_without_the_title_bar_and_all_of_a_batch_is_said_once() {
        let mut tasks = started();
        let number = open(&mut tasks, window(1, (640, 480)));
        let done = asked(
            &mut tasks,
            vec![
                TaskRequest::ActiveWindow {
                    task_id: Some(number),
                },
                TaskRequest::Resize {
                    task_id: number,
                    width: 800,
                    height: 632,
                    live: false,
                },
                TaskRequest::WindowPlaced {
                    task_id: number,
                    place: WindowPlace {
                        left: 10,
                        top: 20,
                        width: 800,
                        height: 632,
                        ..Default::default()
                    },
                },
            ],
        );
        let [told] = configured(&done)[..] else {
            panic!("{done:?}");
        };
        assert_eq!((told.width, told.height), (800, 600));
        assert_eq!((told.left, told.top), (10, 52));
        assert!(told.activated && !told.keeps_size);
    }

    #[test]
    fn l_fr4_a_window_that_only_loses_the_focus_keeps_the_size_its_app_chose() {
        let mut tasks = started();
        let number = open(&mut tasks, window(1, (640, 480)));
        let other = open(&mut tasks, window(2, (640, 480)));
        let active = |task_id| vec![TaskRequest::ActiveWindow { task_id }];
        asked(&mut tasks, active(Some(number)));
        let done = asked(&mut tasks, active(Some(other)));
        let told = configured(&done);
        assert_eq!(told.len(), 2);
        assert!(told.iter().all(|told| told.keeps_size));
        assert_eq!(
            told.iter().map(|told| told.activated).collect::<Vec<_>>(),
            [false, true]
        );
    }

    #[test]
    fn x_fr9_maximizing_says_the_size_with_it() {
        let mut tasks = started();
        let number = open(&mut tasks, window(1, (640, 480)));
        let place = WindowPlace {
            width: 1920,
            height: 1032,
            maximized: true,
            ..Default::default()
        };
        let placed = |place| {
            vec![TaskRequest::WindowPlaced {
                task_id: number,
                place,
            }]
        };
        let done = asked(&mut tasks, placed(place));
        let told = configured(&done)[0];
        assert!(told.maximized && !told.keeps_size);
        assert_eq!((told.width, told.height), (1920, 1000));
        // A move after it says no size.
        let done = asked(&mut tasks, placed(WindowPlace { left: 5, ..place }));
        assert!(configured(&done)[0].keeps_size);
    }

    #[test]
    fn l_fr4_a_monitor_of_another_scale_makes_the_app_draw_at_it() {
        let mut tasks = started();
        let number = open(&mut tasks, window(1, (640, 480)));
        let density = |density_dpi| TaskRequest::SetDensity {
            task_id: number,
            density_dpi,
            forced: false,
        };
        let done = asked(&mut tasks, vec![density(144)]);
        assert_eq!(configured(&done)[0].scale_120, 180);
        let mut drawn = window(1, (960, 720));
        drawn.window.as_mut().unwrap().density_dpi = 144;
        let done = say(&mut tasks, Body::WindowUpdated(drawn));
        assert_eq!(task(&done).density_dpi, 144);
    }

    #[test]
    fn l_fr4_a_menu_is_placed_from_what_its_window_draws() {
        let mut tasks = started();
        let number = open(&mut tasks, window(1, (640, 480)));
        let mut menu = window(2, (200, 300));
        menu.window.as_mut().unwrap().package_name.clear();
        menu.parent_id = 1;
        menu.popup = Some(
            Popup {
                left: 40,
                top: 10,
                touchable: true,
                ..Default::default()
            }
            .into(),
        );
        let done = say(&mut tasks, Body::WindowUpdated(menu));
        let shown = task(&done);
        assert!(shown.task_id > OVERLAY_ID_BASE);
        assert_eq!((shown.bounds.left, shown.bounds.top), (40, 10 + 32));
        assert_eq!(shown.package_name, "dsl.ubuntu.org.gnome.TextEditor");
        assert!(shown.overlay.is_some_and(|menu| menu.touchable));
        assert_eq!(
            done[0],
            Do::Word(shown.task_id, WindowWord::PopupOf(number))
        );
        // It is told nothing of the focus or of being hidden.
        let menu = shown.task_id;
        tasks.listed(&[menu]);
        let shown = TaskRequest::TasksShown {
            task_ids: vec![number],
        };
        assert!(configured(&asked(&mut tasks, vec![shown])).is_empty());
    }

    /// Tasks whose desktop places popups, and its one guest's window under the user's keys.
    fn placed() -> (Tasks, i32) {
        let mut tasks = started();
        tasks.monitors(told_monitors(&[], true));
        let number = open(&mut tasks, window(1, (640, 480)));
        let active = TaskRequest::ActiveWindow {
            task_id: Some(number),
        };
        asked(&mut tasks, vec![active]);
        (tasks, number)
    }

    #[test]
    fn l_fr4_a_desktop_that_places_menus_is_told_how_the_app_wants_them() {
        let (mut tasks, _) = placed();
        let mut menu = window(2, (200, 300));
        menu.parent_id = 1;
        menu.popup = Some(
            Popup {
                left: 40,
                top: 10,
                ..Default::default()
            }
            .into(),
        );
        let place = |done: &[Do]| {
            let at = done.iter().position(|one| matches!(one, Do::Place(..)));
            let shown =
                (done.iter()).position(|one| matches!(one, Do::Change(TaskEvent::Updated(_))));
            assert!(at < shown, "the place is said before the menu is shown");
            match at.map(|at| &done[at]) {
                Some(Do::Place(_, place)) => *place,
                _ => panic!("no place: {done:?}"),
            }
        };
        let done = say(&mut tasks, Body::WindowUpdated(menu.clone()));
        assert_eq!(place(&done), PopupPlace::at((40, 10)));
        // Its other places are numbered as this desktop's are, whatever the guest's are.
        menu.popup = Some(
            Popup {
                beside: Some(control::Rect {
                    left: 1,
                    top: 2,
                    right: 3,
                    bottom: 4,
                }),
                anchor: Edge::BottomLeft as i32,
                gravity: Edge::BottomRight as i32,
                offset_x: 5,
                offset_y: 6,
                adjust: 9,
                body: Some(control::Rect {
                    left: 7,
                    top: 8,
                    right: 190,
                    bottom: 280,
                }),
                ..Default::default()
            }
            .into(),
        );
        let done = say(&mut tasks, Body::WindowUpdated(menu));
        let wanted = PopupPlace {
            beside: Bounds {
                left: 1,
                top: 2,
                right: 3,
                bottom: 4,
            },
            anchor: PopupSide::BottomLeft,
            gravity: PopupSide::BottomRight,
            offset: (5, 6),
            adjust: 9,
            body: Some(Bounds {
                left: 7,
                top: 8,
                right: 190,
                bottom: 280,
            }),
        };
        assert_eq!(place(&done), wanted);
    }

    #[test]
    fn l_fr4_a_menu_of_no_window_opens_from_the_one_the_user_is_in() {
        let (mut tasks, number) = placed();
        let mut menu = window(2, (200, 300));
        menu.popup = Some(Box::default());
        let opened = |done: &[Do]| {
            done.iter().find_map(|one| match one {
                Do::Word(_, WindowWord::PopupOf(parent)) => Some(*parent),
                _ => None,
            })
        };
        let done = say(&mut tasks, Body::WindowUpdated(menu.clone()));
        assert_eq!(opened(&done), Some(number));
        // It stays that window's when another gets the keys.
        let other = open(&mut tasks, window(3, (640, 480)));
        let active = TaskRequest::ActiveWindow {
            task_id: Some(other),
        };
        asked(&mut tasks, vec![active]);
        let done = say(&mut tasks, Body::WindowUpdated(menu));
        assert_eq!(opened(&done), None);
        assert!(task(&done).task_id > OVERLAY_ID_BASE);
    }

    #[test]
    fn l_fr4_the_guests_are_told_of_every_monitor() {
        let screen = |id: &str, main| MonitorScreen {
            monitor: DesktopMonitor {
                id: id.into(),
                dpi: 144,
                main,
                work: (0, 0, 2560, 1380),
            },
            area: (0, 0, 2560, 1440),
            refresh_mhz: 165_000,
        };
        let told = told_monitors(&[screen("one", false), screen("two", true)], false);
        let one = &told.monitors[0];
        assert_eq!((one.scale_120, one.refresh_mhz), (180, 165_000));
        let bottom = |area: Option<control::Rect>| area.map(|area| (area.right, area.bottom));
        assert_eq!(bottom(one.area), Some((2560, 1440)));
        assert_eq!(bottom(one.work_area), Some((2560, 1380)));
        let main = |told: &Monitors| -> Vec<bool> {
            told.monitors.iter().map(|monitor| monitor.main).collect()
        };
        assert_eq!(main(&told), [false, true]);
        assert!(!told.host_places_popups);
        // A desktop that names no main monitor.
        let told = told_monitors(&[screen("one", false), screen("two", false)], true);
        assert_eq!(main(&told), [true, false]);
        assert!(told.host_places_popups);
    }

    #[test]
    fn l_fr4_a_dialog_belongs_to_its_window() {
        let owned = |done: &[Do]| -> Vec<(i32, Option<i32>)> {
            (done.iter())
                .filter_map(|done| match done {
                    Do::Word(number, WindowWord::OwnedBy(owner)) => Some((*number, *owner)),
                    _ => None,
                })
                .collect()
        };
        let dialog = |id: i32, app: &str, parent_id: i32| {
            let mut dialog = window(id, (300, 200));
            dialog.window.as_mut().unwrap().package_name = app.into();
            dialog.parent_id = parent_id;
            Body::WindowUpdated(dialog)
        };
        let mut tasks = started();
        let number = open(&mut tasks, window(1, (640, 480)));

        // The file chooser is a program of its own, and its window a dialog of the app's.
        let done = say(&mut tasks, dialog(2, "portal", 1));
        let chooser = task(&done);
        assert_eq!(chooser.package_name, "dsl.ubuntu.org.gnome.TextEditor");
        assert!(chooser.below_title_bar && chooser.overlay.is_none());
        let chooser = chooser.task_id;
        assert_eq!(owned(&done), [(chooser, Some(number))]);
        assert!(owned(&say(&mut tasks, dialog(2, "portal", 1))).is_empty());
        let done = say(&mut tasks, dialog(2, "portal", 0));
        assert_eq!(owned(&done), [(chooser, None)]);

        // A window of another app that becomes its dialog later moves to its program.
        let done = say(&mut tasks, dialog(3, "other", 0));
        let (alone, other) = (task(&done).task_id, &task(&done).package_name);
        assert_eq!(other, "dsl.ubuntu.other");
        let done = say(&mut tasks, dialog(3, "other", 1));
        assert_eq!(done[1], Do::Ended(alone as u32));
        let moved = task(&done);
        assert_eq!(moved.package_name, "dsl.ubuntu.org.gnome.TextEditor");
        assert_eq!(owned(&done), [(moved.task_id, Some(number))]);

        // Its own dialog, and one of a window that is not there, stand alone.
        for parent in [4, 99] {
            assert!(owned(&say(&mut tasks, dialog(4, "other", parent))).is_empty());
        }
    }

    #[test]
    fn l_fr4_a_pointer_is_where_the_app_drew_what_is_under_it() {
        let mut tasks = started();
        let number = open(&mut tasks, window(7, (640, 480)));
        let (down, mouse) = (PointerAction::Down, PointerTool::Mouse);
        let at = PointerEvent::new(number, down, mouse, (12.0, 40.0));
        let done = tasks.input(InputEvent::Pointer(at));
        let [Do::Tell(GUEST_ID, Body::Pointer(told))] = &done[..] else {
            panic!("{done:?}");
        };
        assert_eq!((told.task_id, told.x, told.y), (7, 12.0, 8.0));
    }

    #[test]
    fn l_fr5_a_word_is_converted_again_by_deleting_it_and_composing_it() {
        let mut tasks = started();
        let number = open(&mut tasks, window(7, (640, 480)));
        let editor = control::ImeEditor {
            task_id: 7,
            kind: control::ImeInputKind::Text as i32,
            text: "say hanja".into(),
            text_start: 100,
            selection_start: 109,
            selection_end: 109,
            ..Default::default()
        };
        say(&mut tasks, Body::ImeEditor(editor));
        let done = tasks.input(InputEvent::Ime(ImeEvent::SetComposingRegion {
            task_id: number,
            start: 104,
            end: 109,
        }));
        let compose = Body::ImeComposition(control::ImeComposition {
            task_id: 7,
            text: "hanja".into(),
            cursor: 5,
        });
        assert_eq!(
            done,
            [
                Do::Tell(
                    GUEST_ID,
                    Body::ImeDeleteSurrounding(control::ImeDeleteSurrounding {
                        task_id: 7,
                        before_length: 5,
                        after_length: 0,
                    })
                ),
                Do::Tell(GUEST_ID, compose)
            ]
        );
    }

    #[test]
    fn l_fr5_a_layout_is_said_once_to_every_guest_and_to_those_that_come() {
        let mut tasks = started();
        let layout = SeatLayout {
            repeat_rate: 30,
            ..Default::default()
        };
        let chosen = |task_id| {
            InputEvent::Seat(SeatInput::Layout {
                task_id,
                layout: layout.clone(),
            })
        };
        assert_eq!(tasks.input(chosen(1)).len(), 1);
        assert!(tasks.input(chosen(2)).is_empty());
        let told = tasks.guest_up(9, "mint", Instant::now());
        assert!(matches!(&told[..], [Do::Tell(9, Body::KeyboardLayout(_))]));
    }

    #[test]
    fn l_fr4_what_makes_no_window_is_left_out() {
        let mut tasks = started();
        for size in [(0, 480), (-5, 10), (640, 100_000)] {
            assert!(say(&mut tasks, Body::WindowUpdated(window(1, size))).is_empty());
        }
        let unknown = Asked {
            window_id: 99,
            call: Some(Call::Move(true)),
        };
        assert!(say(&mut tasks, Body::WindowCall(unknown)).is_empty());
        assert!(!is_app("dsl.ubuntu."));
        assert!(!is_app(r"dsl.ubuntu.a\..\b"));
        assert!(is_app("dsl.ubuntu.3d_viewer"));
    }
}
