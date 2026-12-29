//! The window: a list of the installed systems, and a page for each. libadwaita gives it the
//! system's light or dark style and its accent colour.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::rc::Rc;

use adw::prelude::*;
use gtk::{gio, glib};

use crate::report::{Desktop, Feature, Features, Instance, Port, Report, Setting};
use crate::subsystem::{Following, Program, KINDS};
use crate::texts::{markup, resolve, Texts};
use crate::update::Update;

thread_local! {
    /// The one window, for what the programs say on threads of their own.
    static APP: RefCell<Option<Rc<App>>> = const { RefCell::new(None) };
}

/// Runs the app until its window closes.
pub fn run() -> glib::ExitCode {
    let mut arguments = std::env::args().skip(1);
    // `dsl --state <folder> settings` opens the app on that state.
    let state = arguments
        .find(|word| word == "--state")
        .and_then(|_| arguments.next());
    // The app that runs already comes to the front, unless it shows another state.
    let flags = if state.is_some() {
        gio::ApplicationFlags::NON_UNIQUE
    } else {
        gio::ApplicationFlags::empty()
    };
    let app = adw::Application::builder()
        .application_id(crate::APP_ID)
        .flags(flags)
        .build();
    app.connect_activate(move |app| match app.active_window() {
        Some(window) => window.present(),
        None => build(app, state.clone()),
    });
    // GTK does not see the arguments; they were read above.
    app.run_with_args::<&str>(&[])
}

/// One subsystem: its program, and what that said last.
struct Source {
    program: Program,
    following: Option<Following>,
    /// Which following it is: a line of one that was let go of is not listened to.
    round: u64,
    report: Option<Report>,
    missing: Option<String>,
    update: Update,
}

/// A system by its kind's place in [`KINDS`] and its id.
type Key = (usize, String);

struct App {
    window: adw::ApplicationWindow,
    texts: Texts,
    toasts: adw::ToastOverlay,
    navigation: adw::NavigationView,
    banner: adw::Banner,
    empty: adw::PreferencesGroup,
    list: adw::PreferencesGroup,
    entries: RefCell<Vec<(Key, Entry)>>,
    open: RefCell<Option<Page>>,
    sources: RefCell<Vec<Source>>,
    updates: Vec<UpdateRow>,
}

/// The version of a subsystem, and the button that updates it.
struct UpdateRow {
    row: adw::ActionRow,
    button: gtk::Button,
}

/// A system in the list.
struct Entry {
    row: adw::ActionRow,
    state: gtk::Label,
}

fn build(app: &adw::Application, state: Option<String>) {
    let locales = glib::language_names();
    let texts = Texts::new(resolve(locales.iter().map(|name| name.as_str())));
    let title = texts.get("App_Title");
    let window = adw::ApplicationWindow::builder()
        .application(app)
        .title(&title)
        .icon_name(crate::APP_ID)
        .default_width(760)
        .default_height(720)
        .width_request(360)
        .height_request(360)
        .build();
    let folder = std::env::current_exe()
        .ok()
        .and_then(|own| Some(own.parent()?.to_owned()))
        .unwrap_or_else(|| PathBuf::from("."));
    let sources = KINDS
        .iter()
        .map(|kind| Source {
            program: Program::new(&folder, kind, state.clone()),
            following: None,
            round: 0,
            report: None,
            missing: None,
            update: Update::default(),
        })
        .collect();

    let empty = adw::PreferencesGroup::new();
    let install = adw::ActionRow::builder()
        .title(markup(&texts.get("List_Empty")))
        .subtitle("dsl install")
        .subtitle_selectable(true)
        .build();
    empty.add(&install);
    empty.set_visible(false);
    let list = adw::PreferencesGroup::new();
    let page = adw::PreferencesPage::new();
    page.add(&empty);
    page.add(&list);
    let versions = adw::PreferencesGroup::new();
    let updates: Vec<_> = (0..KINDS.len()).map(update_row).collect();
    for update in &updates {
        versions.add(&update.row);
    }
    page.add(&versions);
    let banner = adw::Banner::new("");
    let view = adw::ToolbarView::new();
    view.add_top_bar(&adw::HeaderBar::new());
    view.add_top_bar(&banner);
    view.set_content(Some(&page));
    let navigation = adw::NavigationView::new();
    navigation.add(&adw::NavigationPage::new(&view, &texts.get("List_Title")));
    let toasts = adw::ToastOverlay::new();
    toasts.set_child(Some(&navigation));
    window.set_content(Some(&toasts));

    let own = Rc::new(App {
        window: window.clone(),
        texts,
        toasts,
        navigation,
        banner,
        empty,
        list,
        entries: RefCell::default(),
        open: RefCell::default(),
        sources: RefCell::new(sources),
        updates,
    });
    APP.set(Some(own.clone()));
    let weak = Rc::downgrade(&own);
    own.navigation.connect_popped(move |_, popped| {
        if let Some(own) = weak.upgrade() {
            // Another page may be open by the time this is told.
            own.open.borrow_mut().take_if(|open| open.page == *popped);
        }
    });
    // Nothing is followed for a window that nobody sees, and a program that ended, as an update
    // ends it, is started again when the user comes back to the window.
    window.connect_suspended_notify(|window| {
        let suspended = window.is_suspended();
        with(|own| if suspended { own.rest() } else { own.follow() });
    });
    window.connect_is_active_notify(|window| {
        if window.is_active() {
            with(App::follow);
        }
    });
    window.connect_close_request(|_| {
        with(App::rest);
        APP.set(None);
        glib::Propagation::Proceed
    });
    window.present();
    own.follow();
}

/// The row of the subsystem at `kind` in [`KINDS`], which shows once its version is known.
fn update_row(kind: usize) -> UpdateRow {
    let button = gtk::Button::builder().valign(gtk::Align::Center).build();
    button.connect_clicked(move |_| with(|own| own.update(kind)));
    let row = adw::ActionRow::builder().visible(false).build();
    row.add_suffix(&button);
    UpdateRow { row, button }
}

/// Does `what` with the window, if it is still there.
fn with(what: impl FnOnce(&Rc<App>)) {
    let own = APP.with_borrow(Clone::clone);
    if let Some(own) = &own {
        what(own);
    }
}

/// Has a screen reader say something that took no focus. GTK can since 4.14, and the app is built
/// for 4.12, so the function is looked for when the app runs; an older GTK says nothing.
fn announce(widget: &impl IsA<gtk::Accessible>, text: &str) {
    use glib::translate::ToGlibPtr;
    use std::ffi::{c_char, c_int, CString};
    type Announce = unsafe extern "C" fn(*mut gtk::ffi::GtkAccessible, *const c_char, c_int);
    const HIGH: c_int = 2;
    // SAFETY: it only looks the name up in what the process has loaded.
    let found = unsafe { libc::dlsym(libc::RTLD_DEFAULT, c"gtk_accessible_announce".as_ptr()) };
    let Ok(text) = CString::new(text) else { return };
    if found.is_null() {
        return;
    }
    // SAFETY: this is the type GTK gives the function of that name.
    let announce = unsafe { std::mem::transmute::<*mut libc::c_void, Announce>(found) };
    let widget: &gtk::Accessible = widget.upcast_ref();
    // SAFETY: the widget and the text live through the call, and GTK copies the text.
    unsafe { announce(widget.to_glib_none().0, text.as_ptr(), HIGH) };
}

fn name(widget: &impl IsA<gtk::Accessible>, label: &str) {
    widget.update_property(&[gtk::accessible::Property::Label(label)]);
}

impl App {
    /// Follows each subsystem whose program does not run.
    fn follow(self: &Rc<Self>) {
        let mut failed = false;
        for (kind, source) in self.sources.borrow_mut().iter_mut().enumerate() {
            if source.following.is_some() {
                continue;
            }
            source.round += 1;
            let round = source.round;
            let told = move |line: Option<String>| {
                glib::MainContext::default()
                    .invoke(move || with(|own| own.told(kind, round, line.as_deref())));
            };
            match source.program.follow(told) {
                Ok(following) => {
                    source.following = Some(following);
                    source.missing = None;
                }
                Err(why) => {
                    source.missing = Some(why);
                    failed = true;
                }
            }
        }
        if failed {
            self.show();
        }
    }

    fn rest(self: &Rc<Self>) {
        for source in self.sources.borrow_mut().iter_mut() {
            source.round += 1;
            source.following = None;
        }
    }

    fn told(self: &Rc<Self>, kind: usize, round: u64, line: Option<&str>) {
        {
            let mut sources = self.sources.borrow_mut();
            let Some(source) = sources.get_mut(kind).filter(|one| one.round == round) else {
                return;
            };
            match line {
                None => {
                    source.following = None;
                    return;
                }
                // A line that is no report changes nothing of what is shown.
                Some(line) => match Report::parse(line) {
                    Some(report) => {
                        source.update.told(&report);
                        source.report = Some(report);
                    }
                    None => return,
                },
            }
        }
        self.show();
    }

    /// Every system, each kind's together.
    fn instances(&self) -> Vec<(Key, Instance)> {
        let sources = self.sources.borrow();
        let of = |(kind, source): (usize, &Source)| {
            let all = source.report.iter().flat_map(|report| &report.instances);
            all.map(move |one| ((kind, one.id.clone()), one.clone()))
                .collect::<Vec<_>>()
        };
        sources.iter().enumerate().flat_map(of).collect()
    }

    fn show(self: &Rc<Self>) {
        let instances = self.instances();
        self.show_list(&instances);
        self.show_banner(instances.is_empty());
        self.show_updates();
        let gone = {
            let open = self.open.borrow();
            open.as_ref().is_some_and(|page| {
                match instances.iter().find(|(key, _)| *key == page.key) {
                    Some((_, instance)) => {
                        page.show(self, instance);
                        false
                    }
                    None => true,
                }
            })
        };
        // The page of a system that was removed.
        if gone {
            self.navigation.pop();
        }
    }

    fn show_banner(&self, none: bool) {
        let sources = self.sources.borrow();
        let missing = sources.iter().find_map(|source| source.missing.clone());
        let unreachable =
            (sources.iter()).any(|one| one.report.as_ref().is_some_and(|one| one.unreachable));
        let known = sources.iter().all(|source| source.report.is_some());
        self.empty.set_visible(none && known);
        let text = match missing {
            Some(why) => Some(
                self.texts
                    .fill("Notice", &[&self.texts.get("Missing_Title"), &why]),
            ),
            None if unreachable => Some(self.texts.get("Unreachable_Text")),
            None => None,
        };
        if let Some(text) = &text {
            let title = markup(text);
            let new = !self.banner.is_revealed() || self.banner.title() != title;
            self.banner.set_title(&title);
            if new {
                announce(&self.banner, text);
            }
        }
        self.banner.set_revealed(text.is_some());
    }

    fn show_updates(&self) {
        let sources = self.sources.borrow();
        for (kind, (row, source)) in self.updates.iter().zip(sources.iter()).enumerate() {
            let title = source.update.title(KINDS[kind].tag);
            row.row.set_visible(source.report.is_some());
            row.row.set_title(&markup(&title));
            let text = source.update.text(&self.texts);
            let shown = markup(&text);
            if row.row.subtitle().unwrap_or_default() != shown {
                row.row.set_subtitle(&shown);
                // The focus stays on the button, so a screen reader is told.
                announce(&row.row, &text);
            }
            let button = source.update.button(&self.texts);
            row.button.set_label(&button);
            name(
                &row.button,
                &self.texts.fill("Item_Name", &[&button, &title]),
            );
            row.button.set_sensitive(!source.update.is_busy());
        }
    }

    /// Does what the button of a subsystem's version says.
    fn update(self: &Rc<Self>, kind: usize) {
        let (program, words) = {
            let mut sources = self.sources.borrow_mut();
            let Some(words) = sources[kind].update.press() else {
                return;
            };
            (sources[kind].program.clone(), words)
        };
        self.show_updates();
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let done = gio::spawn_blocking(move || program.run(&words)).await;
            if let (Some(own), Ok(ended)) = (weak.upgrade(), done) {
                own.sources.borrow_mut()[kind].update.done(ended);
                own.show_updates();
            }
        });
    }

    fn show_list(self: &Rc<Self>, instances: &[(Key, Instance)]) {
        let mut entries = self.entries.borrow_mut();
        // The rows stay while the systems do, so that the keyboard's focus stays too.
        if !entries
            .iter()
            .map(|(key, _)| key)
            .eq(instances.iter().map(|(key, _)| key))
        {
            for (_, entry) in entries.drain(..) {
                self.list.remove(&entry.row);
            }
            for (key, _) in instances {
                let entry = self.entry(key);
                self.list.add(&entry.row);
                entries.push((key.clone(), entry));
            }
        }
        for ((_, entry), ((kind, _), instance)) in entries.iter().zip(instances) {
            entry.row.set_title(&markup(&instance.name));
            let mut about = self.texts.get(&format!("Kind_{}", KINDS[*kind].tag));
            if !instance.problem.is_empty() {
                about = format!("{about}\n{}", instance.problem);
            }
            entry.row.set_subtitle(&markup(&about));
            entry.state.set_label(&instance.state_text(&self.texts));
        }
    }

    fn entry(self: &Rc<Self>, key: &Key) -> Entry {
        let state = gtk::Label::new(None);
        state.add_css_class("dim-label");
        let row = adw::ActionRow::builder().activatable(true).build();
        row.add_suffix(&state);
        row.add_suffix(&gtk::Image::from_icon_name("go-next-symbolic"));
        let (weak, key) = (Rc::downgrade(self), key.clone());
        row.connect_activated(move |_| {
            if let Some(own) = weak.upgrade() {
                own.open(&key);
            }
        });
        Entry { row, state }
    }

    fn open(self: &Rc<Self>, key: &Key) {
        let all = self.instances();
        let Some((key, instance)) = all.into_iter().find(|(own, _)| own == key) else {
            return;
        };
        let page = Page::new(self, key, &instance);
        page.show(self, &instance);
        self.navigation.push(&page.page);
        self.open.replace(Some(page));
    }

    /// Has a system's program make a change. It is told as any other change is; one that was
    /// refused is said, and everything is shown as it still is.
    fn change(self: &Rc<Self>, kind: usize, words: Vec<String>) {
        self.change_then(kind, words, || {});
    }

    /// The same, and calls `ended` when it was made or refused.
    fn change_then(
        self: &Rc<Self>,
        kind: usize,
        words: Vec<String>,
        ended: impl FnOnce() + 'static,
    ) {
        let program = self.sources.borrow()[kind].program.clone();
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let done = gio::spawn_blocking(move || program.run(&words)).await;
            if let (Some(own), Ok(Err(why))) = (weak.upgrade(), done) {
                own.refuse(&why);
            }
            ended();
        });
    }

    fn refuse(self: &Rc<Self>, why: &str) {
        let title = self.texts.get("Error_Title");
        let text = self.texts.fill("Notice", &[&title, why]);
        self.toasts.add_toast(adw::Toast::new(&markup(&text)));
        announce(&self.toasts, &text);
        self.show();
        // What was typed or switched goes back.
        if let Some(page) = self.open.borrow().as_ref() {
            page.reset();
        }
    }
}

/// The page of one system.
struct Page {
    key: Key,
    page: adw::NavigationPage,
    state: adw::PreferencesGroup,
    default: Rc<SwitchRow>,
    options: adw::PreferencesGroup,
    option_rows: RefCell<BTreeMap<String, OptionRow>>,
    ports: adw::PreferencesGroup,
    no_ports: adw::ActionRow,
    port_rows: RefCell<BTreeMap<(u16, bool), Rc<PortRow>>>,
    folders: adw::PreferencesGroup,
    share_rows: RefCell<BTreeMap<String, Rc<SwitchRow>>>,
    folder_rows: RefCell<BTreeMap<String, adw::ActionRow>>,
    desktops: adw::PreferencesGroup,
    desktop_rows: RefCell<BTreeMap<String, Rc<DesktopRow>>>,
    features: FeatureList,
}

impl Page {
    fn new(app: &Rc<App>, key: Key, instance: &Instance) -> Page {
        let texts = &app.texts;
        let state = adw::PreferencesGroup::new();
        let default = SwitchRow::new(app, &key, &texts.get("Default_Title"), |instance, _| {
            instance.make_default()
        });
        (default.row).set_subtitle(&markup(&texts.get("Default_Text")));
        state.add(&default.row);
        let desktops = adw::PreferencesGroup::builder()
            .title(markup(&texts.get("Desktops_Title")))
            .description(markup(&texts.get("Desktops_Text")))
            .build();
        let options = adw::PreferencesGroup::builder()
            .title(markup(&texts.get("Options_Title")))
            .description(markup(&texts.get("Options_Text")))
            .build();
        let ports = adw::PreferencesGroup::builder()
            .title(markup(&texts.get("Ports_Title")))
            .description(markup(&texts.get("Ports_Text")))
            .build();
        let no_ports = adw::ActionRow::builder()
            .title(markup(&texts.get("Ports_Empty")))
            .build();
        ports.add(&no_ports);
        let folders = adw::PreferencesGroup::builder()
            .title(markup(&texts.get("Folders_Title")))
            .description(markup(&texts.get("Folders_Text")))
            .build();
        let add = gtk::Button::from_icon_name("list-add-symbolic");
        add.add_css_class("flat");
        add.set_valign(gtk::Align::Center);
        add.set_tooltip_text(Some(&texts.get("Folder_Add")));
        name(&add, &texts.get("Folder_Add"));
        folders.set_header_suffix(Some(&add));
        {
            let (weak, key) = (Rc::downgrade(app), key.clone());
            add.connect_clicked(move |_| {
                if let Some(app) = weak.upgrade() {
                    add_folder(&app, &key);
                }
            });
        }
        let content = adw::PreferencesPage::new();
        content.add(&state);
        content.add(&desktops);
        content.add(&options);
        content.add(&ports);
        content.add(&folders);
        let features = FeatureList::new(app, &key);
        for group in [&features.about, &features.search, &features.list] {
            content.add(group);
        }
        let view = adw::ToolbarView::new();
        view.add_top_bar(&adw::HeaderBar::new());
        view.set_content(Some(&content));
        Page {
            key,
            page: adw::NavigationPage::new(&view, &instance.name),
            state,
            default,
            options,
            option_rows: RefCell::default(),
            ports,
            no_ports,
            port_rows: RefCell::default(),
            folders,
            share_rows: RefCell::default(),
            folder_rows: RefCell::default(),
            desktops,
            desktop_rows: RefCell::default(),
            features,
        }
    }

    fn show(&self, app: &Rc<App>, instance: &Instance) {
        self.state
            .set_title(&markup(&instance.state_text(&app.texts)));
        self.state.set_description(Some(&markup(&instance.problem)));
        self.default.show(instance.default);
        // Another one is made the default there, so this one is never turned off.
        self.default.switch.set_sensitive(!instance.default);
        let mut rows = self.option_rows.borrow_mut();
        show_options(app, &self.key, &self.options, &mut rows, &instance.options);
        self.show_desktops(app, instance);
        self.show_ports(app, instance);
        self.show_folders(app, instance);
        (self.features).show(app, &self.key, instance.features.as_ref());
    }

    fn show_desktops(&self, app: &Rc<App>, instance: &Instance) {
        self.desktops.set_visible(!instance.desktops.is_empty());
        let mut rows = self.desktop_rows.borrow_mut();
        rows.retain(|id, row| {
            let stays = instance.desktops.iter().any(|one| one.id == *id);
            if !stays {
                self.desktops.remove(&row.row);
            }
            stays
        });
        for desktop in &instance.desktops {
            let row = rows.entry(desktop.id.clone()).or_insert_with(|| {
                let row = DesktopRow::new(app, &self.key, desktop);
                self.desktops.add(&row.row);
                row
            });
            row.show(app, desktop);
        }
    }

    fn show_ports(&self, app: &Rc<App>, instance: &Instance) {
        let mut rows = self.port_rows.borrow_mut();
        rows.retain(|port, row| {
            let stays = instance.ports.iter().any(|one| one.id() == *port);
            if !stays {
                self.ports.remove(&row.row);
            }
            stays
        });
        for port in &instance.ports {
            let row = rows.entry(port.id()).or_insert_with(|| {
                let row = PortRow::new(app, &self.key, port);
                self.ports.add(&row.row);
                row
            });
            row.show(app, port);
        }
        self.no_ports.set_visible(rows.is_empty());
    }

    fn show_folders(&self, app: &Rc<App>, instance: &Instance) {
        let mut shares = self.share_rows.borrow_mut();
        for share in &instance.shares {
            if !shares.contains_key(&share.name) {
                let title = app.texts.get(&format!("Share_{}", share.name));
                let name = share.name.clone();
                let row = SwitchRow::new(app, &self.key, &title, move |instance, on| {
                    instance.share(&name, on)
                });
                self.folders.add(&row.row);
                shares.insert(share.name.clone(), row);
            }
            shares[&share.name].show(share.on);
        }
        let mut folders = self.folder_rows.borrow_mut();
        folders.retain(|path, row| {
            let stays = instance.folders.contains(path);
            if !stays {
                self.folders.remove(row);
            }
            stays
        });
        for path in &instance.folders {
            if !folders.contains_key(path) {
                let row = folder_row(app, &self.key, path);
                self.folders.add(&row);
                folders.insert(path.clone(), row);
            }
        }
    }

    /// Shows again what each row has, over what was typed or switched.
    fn reset(&self) {
        self.default.show(self.default.on.get());
        let offline = &self.features.offline;
        offline.show(offline.on.get());
        let features = self.features.options.borrow();
        for row in self.option_rows.borrow().values().chain(features.values()) {
            row.reset();
        }
        for row in self.port_rows.borrow().values() {
            row.reset();
        }
        for row in self.share_rows.borrow().values() {
            row.show(row.on.get());
        }
    }
}

fn show_options(
    app: &Rc<App>,
    key: &Key,
    group: &adw::PreferencesGroup,
    rows: &mut BTreeMap<String, OptionRow>,
    settings: &[Setting],
) {
    for setting in settings {
        if !rows.contains_key(&setting.name) {
            let row = OptionRow::new(app, key, setting);
            group.add(row.widget());
            rows.insert(setting.name.clone(), row);
        }
        rows[&setting.name].show(setting);
    }
}

/// A desktop that a system has or can have.
struct DesktopRow {
    row: adw::ActionRow,
    add: gtk::Button,
    remove: gtk::Button,
    /// The user pressed the button once, and was told that its files are deleted.
    asks: Cell<bool>,
}

impl DesktopRow {
    fn new(app: &Rc<App>, key: &Key, desktop: &Desktop) -> Rc<DesktopRow> {
        let row = adw::ActionRow::builder()
            .title(markup(&desktop.name))
            .build();
        let button = |label: &str| {
            let label = app.texts.get(label);
            let button = gtk::Button::builder()
                .label(&label)
                .valign(gtk::Align::Center)
                .build();
            name(
                &button,
                &app.texts.fill("Item_Name", &[&label, &desktop.name]),
            );
            row.add_suffix(&button);
            button
        };
        let (add, remove) = (button("Feature_Add"), button("Feature_Remove"));
        let own = Rc::new(DesktopRow {
            row,
            add,
            remove,
            asks: Cell::new(false),
        });
        for (button, adds) in [(&own.add, true), (&own.remove, false)] {
            let (weak, key, id) = (Rc::downgrade(app), key.clone(), desktop.id.clone());
            let row = Rc::downgrade(&own);
            button.connect_clicked(move |button| {
                let (Some(app), Some(row)) = (weak.upgrade(), row.upgrade()) else {
                    return;
                };
                let Some(instance) = now(&app, &key) else {
                    return;
                };
                let desktop = instance.desktops.iter().find(|one| one.id == id);
                let Some(desktop) = desktop else { return };
                let asks = !adds && desktop.deletes_files() && !row.asks.get();
                row.asks.set(asks);
                if !asks {
                    change_by(&app, &key, button, instance.desktop(&id, adds));
                }
                row.show(&app, desktop);
            });
        }
        own
    }

    fn show(&self, app: &App, desktop: &Desktop) {
        let texts = &app.texts;
        let asks = self.asks.get() && desktop.deletes_files();
        self.asks.set(asks);
        let (text, label) = match asks {
            true => (texts.get("Desktop_Deletes"), "Desktop_Delete"),
            false => (desktop.text(texts), "Feature_Remove"),
        };
        self.row.set_subtitle(&markup(&text));
        let label = texts.get(label);
        self.remove.set_label(&label);
        name(
            &self.remove,
            &texts.fill("Item_Name", &[&label, &desktop.name]),
        );
        self.add.set_visible(!desktop.added);
        self.remove.set_visible(desktop.added);
    }
}

/// The features of a system: those that are on this computer, or every one that a search finds.
struct FeatureList {
    about: adw::PreferencesGroup,
    options: RefCell<BTreeMap<String, OptionRow>>,
    offline: Rc<SwitchRow>,
    always: gtk::Label,
    shared: gtk::Label,
    unchosen: gtk::Button,
    search: adw::PreferencesGroup,
    entry: gtk::SearchEntry,
    list: adw::PreferencesGroup,
    none: adw::ActionRow,
    rows: RefCell<Vec<FeatureRow>>,
    more: gtk::Button,
    /// How many rows there are at the most.
    most: Cell<usize>,
}

/// How many rows are drawn at once, and more each time the user asks.
const FEATURES: usize = 100;

impl FeatureList {
    fn new(app: &Rc<App>, key: &Key) -> FeatureList {
        let texts = &app.texts;
        let about = adw::PreferencesGroup::builder()
            .title(markup(&texts.get("Features_Title")))
            .description(markup(&texts.get("Features_Text")))
            .build();
        let unchosen = gtk::Button::builder()
            .label(texts.get("Features_RemoveUnchosen"))
            .halign(gtk::Align::Start)
            .margin_top(12)
            .build();
        about.add(&unchosen);
        let title = texts.get("Offline_Title");
        let offline = SwitchRow::new(app, key, &title, |instance, on| {
            instance.turn("offline", on)
        });
        about.add(&offline.row);
        let of_part = |title: &str| {
            let size = gtk::Label::new(None);
            size.add_css_class("dim-label");
            let row = adw::ActionRow::builder()
                .title(markup(&texts.get(title)))
                .build();
            row.add_suffix(&size);
            about.add(&row);
            size
        };
        let (always, shared) = (of_part("Features_Always"), of_part("Features_Shared"));
        let search = adw::PreferencesGroup::new();
        let words = texts.get("Features_Search");
        let entry = gtk::SearchEntry::builder().placeholder_text(&words).build();
        name(&entry, &words);
        search.add(&entry);
        let list = adw::PreferencesGroup::new();
        let none = adw::ActionRow::builder()
            .title(markup(&texts.get("Features_None")))
            .build();
        list.add(&none);
        let more = gtk::Button::builder()
            .label(texts.get("Features_More"))
            .halign(gtk::Align::Start)
            .margin_top(12)
            .build();
        list.add(&more);
        {
            let (weak, key) = (Rc::downgrade(app), key.clone());
            unchosen.connect_clicked(move |button| {
                let Some(app) = weak.upgrade() else { return };
                let Some(instance) = now(&app, &key) else {
                    return;
                };
                change_by(&app, &key, button, instance.remove_unchosen());
            });
        }
        let look = |most: fn(usize) -> usize| {
            let (weak, key) = (Rc::downgrade(app), key.clone());
            move || {
                let Some(app) = weak.upgrade() else { return };
                let instance = now(&app, &key);
                if let (Some(page), Some(instance)) = (app.open.borrow().as_ref(), instance) {
                    let own = &page.features;
                    own.most.set(most(own.most.get()));
                    own.show(&app, &key, instance.features.as_ref());
                };
            }
        };
        let (searched, asked) = (look(|_| FEATURES), look(|most| most + FEATURES));
        entry.connect_search_changed(move |_| searched());
        more.connect_clicked(move |_| asked());
        FeatureList {
            about,
            options: RefCell::default(),
            offline,
            always,
            shared,
            unchosen,
            search,
            entry,
            list,
            none,
            rows: RefCell::default(),
            more,
            most: Cell::new(FEATURES),
        }
    }

    fn show(&self, app: &Rc<App>, key: &Key, features: Option<&Features>) {
        for group in [&self.about, &self.search, &self.list] {
            group.set_visible(features.is_some());
        }
        let Some(features) = features else { return };
        show_options(
            app,
            key,
            &self.about,
            &mut self.options.borrow_mut(),
            &features.options,
        );
        self.offline.show(features.offline.on);
        let text = features.offline.text(&app.texts, size_text);
        self.offline.row.set_subtitle(&markup(&text));
        self.always.set_label(&glib::format_size(features.always));
        self.shared.set_label(&glib::format_size(features.shared));
        self.unchosen.set_visible(features.has_unchosen());
        let found = features.found(&self.entry.text());
        let shown = &found[..found.len().min(self.most.get())];
        let count = [shown.len().to_string(), found.len().to_string()];
        let count = app.texts.fill("Features_Count", &[&count[0], &count[1]]);
        self.search.set_description(Some(&markup(&count)));
        self.none
            .set_visible(found.is_empty() && !self.entry.text().is_empty());
        self.more.set_visible(shown.len() < found.len());
        let mut rows = self.rows.borrow_mut();
        // The rows stay while the features do, so that the keyboard's focus stays too.
        let names = rows.iter().map(|row| &row.name);
        if !names.eq(shown.iter().map(|one| &one.name)) {
            for row in rows.drain(..) {
                self.list.remove(&row.row);
            }
            for one in shown {
                let row = FeatureRow::new(app, key, &one.name);
                self.list.add(&row.row);
                rows.push(row);
            }
        }
        for (row, one) in rows.iter().zip(shown) {
            row.show(app, one);
        }
    }
}

struct FeatureRow {
    name: String,
    row: adw::ActionRow,
    size: gtk::Label,
    add: gtk::Button,
    remove: gtk::Button,
}

impl FeatureRow {
    fn new(app: &Rc<App>, key: &Key, feature: &str) -> FeatureRow {
        let row = adw::ActionRow::builder().title(markup(feature)).build();
        let size = gtk::Label::new(None);
        size.add_css_class("dim-label");
        row.add_suffix(&size);
        let button = |label: &str, adds: bool| {
            let label = app.texts.get(label);
            let button = gtk::Button::builder()
                .label(&label)
                .valign(gtk::Align::Center)
                .build();
            name(&button, &app.texts.fill("Item_Name", &[&label, feature]));
            let (weak, key, feature) = (Rc::downgrade(app), key.clone(), feature.to_owned());
            button.connect_clicked(move |button| {
                let Some(app) = weak.upgrade() else { return };
                if let Some(instance) = now(&app, &key) {
                    change_by(&app, &key, button, instance.feature(&feature, adds));
                }
            });
            row.add_suffix(&button);
            button
        };
        let (add, remove) = (button("Feature_Add", true), button("Feature_Remove", false));
        FeatureRow {
            name: feature.to_owned(),
            row,
            size,
            add,
            remove,
        }
    }

    fn show(&self, app: &App, feature: &Feature) {
        let texts = &app.texts;
        self.row.set_subtitle(&markup(&feature.text(texts, date)));
        let size = Some(feature.size).filter(|size| *size > 0);
        self.size
            .set_label(&size.map(glib::format_size).unwrap_or_default());
        self.add.set_visible(feature.offers_add());
        self.remove.set_visible(feature.offers_remove());
        let tip = |key: &str, size: u64| texts.fill(key, &[&glib::format_size(size)]);
        self.add
            .set_tooltip_text(Some(&tip("Feature_Comes", feature.comes)));
        self.remove
            .set_tooltip_text(Some(&tip("Feature_Frees", feature.frees)));
    }
}

fn size_text(bytes: u64) -> String {
    glib::format_size(bytes).to_string()
}

/// Has a change made that may take a while: its button waits for it.
fn change_by(app: &Rc<App>, key: &Key, button: &gtk::Button, words: Vec<String>) {
    button.set_sensitive(false);
    let button = button.clone();
    app.change_then(key.0, words, move || button.set_sensitive(true));
}

/// A day such as `2026-12-27` as the user's locale writes it.
fn date(day: &str) -> String {
    let mut parts = day.split('-').map(str::parse::<i32>);
    let mut part = || parts.next()?.ok();
    let mut written = || {
        let (year, month, day) = (part()?, part()?, part()?);
        let day = glib::DateTime::from_utc(year, month, day, 0, 0, 0.0).ok()?;
        day.format("%x").ok()
    };
    written().map_or_else(|| day.to_owned(), |text| text.to_string())
}

/// A switch that asks for a change when the user turns it, and not when it shows one.
fn switch(label: &str, turned: impl Fn(bool) + 'static) -> (gtk::Switch, glib::SignalHandlerId) {
    let switch = gtk::Switch::builder().valign(gtk::Align::Center).build();
    name(&switch, label);
    let handler = switch.connect_active_notify(move |switch| turned(switch.is_active()));
    (switch, handler)
}

fn show_switch(switch: &gtk::Switch, handler: &glib::SignalHandlerId, on: bool) {
    switch.block_signal(handler);
    switch.set_active(on);
    switch.unblock_signal(handler);
}

/// Calls `done` once the user is done with what they typed: at Enter, or on leaving it.
fn when_typed(entry: &gtk::Entry, done: impl Fn() + 'static) {
    let done = Rc::new(done);
    {
        let done = done.clone();
        entry.connect_activate(move |_| done());
    }
    let focus = gtk::EventControllerFocus::new();
    focus.connect_leave(move |_| done());
    entry.add_controller(focus);
}

/// The system as it is now, for a change that is asked of it.
fn now(app: &App, key: &Key) -> Option<Instance> {
    let all = app.instances();
    all.into_iter()
        .find(|(own, _)| own == key)
        .map(|(_, instance)| instance)
}

struct PortRow {
    row: adw::ActionRow,
    entry: gtk::Entry,
    switch: gtk::Switch,
    turned: glib::SignalHandlerId,
    shown: RefCell<Port>,
}

impl PortRow {
    fn new(app: &Rc<App>, key: &Key, port: &Port) -> Rc<PortRow> {
        let title = port.title(&app.texts);
        let host = app.texts.get("Port_Host");
        let entry = gtk::Entry::builder()
            .valign(gtk::Align::Center)
            .max_length(5)
            .width_chars(6)
            .max_width_chars(6)
            .input_purpose(gtk::InputPurpose::Digits)
            .tooltip_text(&host)
            .text(port.host_port.to_string())
            .build();
        name(&entry, &app.texts.fill("Item_Name", &[&host, &title]));
        let id = port.id();
        let (switch, turned) = {
            let (weak, key) = (Rc::downgrade(app), key.clone());
            switch(&title, move |on| {
                let Some(app) = weak.upgrade() else { return };
                let Some(instance) = now(&app, &key) else {
                    return;
                };
                if let Some(port) = instance.ports.iter().find(|one| one.id() == id) {
                    app.change(key.0, instance.open(port, on));
                }
            })
        };
        let row = adw::ActionRow::builder().title(markup(&title)).build();
        row.add_suffix(&entry);
        row.add_suffix(&switch);
        let own = Rc::new(PortRow {
            row,
            entry,
            switch,
            turned,
            shown: RefCell::new(port.clone()),
        });
        let typed = {
            let (weak, own, key) = (Rc::downgrade(app), Rc::downgrade(&own), key.clone());
            move || {
                if let (Some(app), Some(own)) = (weak.upgrade(), own.upgrade()) {
                    own.typed(&app, &key);
                }
            }
        };
        when_typed(&own.entry, typed);
        own
    }

    fn typed(&self, app: &Rc<App>, key: &Key) {
        let Some(instance) = now(app, key) else {
            return;
        };
        // A row that goes away or cannot be changed any more loses the focus too.
        let port = self.shown.borrow().clone();
        let now = instance.ports.iter().find(|one| one.id() == port.id());
        if !now.is_some_and(|now| now.changeable) {
            return;
        }
        match instance.move_port(&port, &self.entry.text(), &app.texts) {
            Ok(None) => self.reset(),
            Ok(Some(words)) => app.change(key.0, words),
            Err(why) => app.refuse(&why),
        }
    }

    fn show(&self, app: &Rc<App>, port: &Port) {
        self.row.set_subtitle(&markup(&port.text(&app.texts)));
        self.entry.set_sensitive(port.changeable);
        self.switch.set_sensitive(port.changeable);
        let before = self.shown.replace(port.clone());
        // What is being typed stays while something else changes.
        if before.host_port != port.host_port {
            self.entry.set_text(&port.host_port.to_string());
        }
        show_switch(&self.switch, &self.turned, port.open);
    }

    fn reset(&self) {
        let (host_port, open) = {
            let shown = self.shown.borrow();
            (shown.host_port, shown.open)
        };
        self.entry.set_text(&host_port.to_string());
        show_switch(&self.switch, &self.turned, open);
    }
}

/// A setting that is a switch or a text.
enum OptionRow {
    Switch(Rc<SwitchRow>),
    Text(Rc<TextRow>),
}

impl OptionRow {
    fn new(app: &Rc<App>, key: &Key, setting: &Setting) -> OptionRow {
        let title = setting.title(&app.texts);
        if !setting.switch {
            return OptionRow::Text(TextRow::new(app, key, &title, setting));
        }
        let name = setting.name.clone();
        let row = SwitchRow::new(app, key, &title, move |instance, on| {
            instance.turn(&name, on)
        });
        OptionRow::Switch(row)
    }

    fn widget(&self) -> &adw::ActionRow {
        match self {
            OptionRow::Switch(row) => &row.row,
            OptionRow::Text(row) => &row.row,
        }
    }

    fn show(&self, setting: &Setting) {
        match self {
            OptionRow::Switch(row) => row.show(setting.value == "on"),
            OptionRow::Text(row) => {
                row.offer(setting);
                let before = row.shown.replace(setting.clone());
                // What is being typed stays while something else changes.
                if before.value != setting.value {
                    row.entry.set_text(&setting.value);
                }
            }
        }
    }

    fn reset(&self) {
        match self {
            OptionRow::Switch(row) => row.show(row.on.get()),
            OptionRow::Text(row) => row.reset(),
        }
    }
}

struct TextRow {
    row: adw::ActionRow,
    entry: gtk::Entry,
    /// Opens the terminal that asks for the default user, while there is none.
    set_up: gtk::Button,
    /// Says that there is none.
    none: String,
    shown: RefCell<Setting>,
}

impl TextRow {
    fn new(app: &Rc<App>, key: &Key, title: &str, setting: &Setting) -> Rc<TextRow> {
        let entry = gtk::Entry::builder()
            .valign(gtk::Align::Center)
            .width_chars(16)
            .text(&setting.value)
            .build();
        name(&entry, title);
        let row = adw::ActionRow::builder().title(markup(title)).build();
        let label = app.texts.get("User_SetUp");
        let set_up = gtk::Button::builder()
            .label(&label)
            .valign(gtk::Align::Center)
            .build();
        name(&set_up, &app.texts.fill("Item_Name", &[&label, title]));
        row.add_suffix(&set_up);
        row.add_suffix(&entry);
        {
            let (weak, key) = (Rc::downgrade(app), key.clone());
            set_up.connect_clicked(move |_| {
                if let Some(app) = weak.upgrade() {
                    if let Some(instance) = now(&app, &key) {
                        app.change(key.0, instance.set_up_user());
                    }
                }
            });
        }
        let own = Rc::new(TextRow {
            row,
            entry,
            set_up,
            none: markup(&app.texts.get("User_None")),
            shown: RefCell::new(setting.clone()),
        });
        own.offer(setting);
        let typed = {
            let (weak, own, key) = (Rc::downgrade(app), Rc::downgrade(&own), key.clone());
            move || {
                if let (Some(app), Some(own)) = (weak.upgrade(), own.upgrade()) {
                    own.typed(&app, &key);
                }
            }
        };
        when_typed(&own.entry, typed);
        own
    }

    fn offer(&self, setting: &Setting) {
        let none = setting.needs_user();
        self.set_up.set_visible(none);
        self.row.set_subtitle(if none { &self.none } else { "" });
    }

    fn typed(&self, app: &Rc<App>, key: &Key) {
        let Some(instance) = now(app, key) else {
            return;
        };
        let words = instance.set(&self.shown.borrow(), &self.entry.text());
        match words {
            Some(words) => app.change(key.0, words),
            None => self.reset(),
        }
    }

    fn reset(&self) {
        let value = self.shown.borrow().value.clone();
        self.entry.set_text(&value);
    }
}

struct SwitchRow {
    row: adw::ActionRow,
    switch: gtk::Switch,
    turned: glib::SignalHandlerId,
    on: Cell<bool>,
}

impl SwitchRow {
    /// A switch by which the system is asked for the change that `words` says.
    fn new(
        app: &Rc<App>,
        key: &Key,
        title: &str,
        words: impl Fn(&Instance, bool) -> Vec<String> + 'static,
    ) -> Rc<SwitchRow> {
        let (switch, turned) = {
            let (weak, key) = (Rc::downgrade(app), key.clone());
            switch(title, move |on| {
                if let Some(app) = weak.upgrade() {
                    if let Some(instance) = now(&app, &key) {
                        app.change(key.0, words(&instance, on));
                    }
                }
            })
        };
        let row = adw::ActionRow::builder().title(markup(title)).build();
        row.add_suffix(&switch);
        row.set_activatable_widget(Some(&switch));
        Rc::new(SwitchRow {
            row,
            switch,
            turned,
            on: Cell::new(false),
        })
    }

    fn show(&self, on: bool) {
        self.on.set(on);
        show_switch(&self.switch, &self.turned, on);
    }
}

fn folder_row(app: &Rc<App>, key: &Key, path: &str) -> adw::ActionRow {
    let remove = gtk::Button::from_icon_name("user-trash-symbolic");
    remove.add_css_class("flat");
    remove.set_valign(gtk::Align::Center);
    let label = app.texts.get("Folder_Remove");
    remove.set_tooltip_text(Some(&label));
    name(&remove, &app.texts.fill("Item_Name", &[&label, path]));
    let row = adw::ActionRow::builder().title(markup(path)).build();
    row.add_suffix(&remove);
    let (weak, key, path) = (Rc::downgrade(app), key.clone(), path.to_owned());
    remove.connect_clicked(move |_| {
        if let Some(app) = weak.upgrade() {
            if let Some(instance) = now(&app, &key) {
                app.change(key.0, instance.share(&path, false));
            }
        }
    });
    row
}

fn add_folder(app: &Rc<App>, key: &Key) {
    let dialog = gtk::FileDialog::builder()
        .title(app.texts.get("Folder_Add"))
        .build();
    let (weak, key) = (Rc::downgrade(app), key.clone());
    dialog.select_folder(Some(&app.window), gio::Cancellable::NONE, move |chosen| {
        let path = chosen.ok().and_then(|folder| folder.path());
        if let (Some(app), Some(path)) = (weak.upgrade(), path) {
            if let Some(instance) = now(&app, &key) {
                app.change(key.0, instance.share(&path.display().to_string(), true));
            }
        }
    });
}
