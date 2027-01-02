//! The licence screen: a page of the app's navigation with the list of works, and a page for the work that is opened.
//! A page has what it shows, so that all of it is let go of when the user goes back.

use std::cell::RefCell;
use std::rc::Rc;

use adw::prelude::*;
use gtk::{gio, glib};

use crate::{read, rows, Folder, Row, Shown, Text, Words, Work};

/// How many of a work's holders its page shows at first. Some have more than a hundred.
const FIRST_HOLDERS: usize = 12;
const WIDTH: i32 = 760;

/// What the screen takes from the app it is in.
#[derive(Clone, Copy)]
pub struct App {
    /// Pango markup that draws a text with its words kept whole, as the app's own pages do.
    pub markup: fn(&str) -> String,
    /// Has a screen reader say something that took no focus.
    pub announce: fn(&gtk::Accessible, &str),
}

/// What the pages of the screen share while any of them is open.
struct Screen {
    words: Words,
    navigation: glib::WeakRef<adw::NavigationView>,
    app: App,
    /// Where another list is that a work says it has.
    more: Box<More>,
}

type More = dyn Fn(&str) -> Option<Folder>;

/// The last page is gone, and what it showed with it.
impl Drop for Screen {
    fn drop(&mut self) {
        // The widgets go right after this, and then the C library still keeps their pages.
        glib::idle_add_once(dsx_base::heap::give_back);
    }
}

/// The row of a page that opens the screen in `navigation`: `folders` have the lists, and `more` says where another list
/// is that a work names. `text` is the line under its title, where the app has one of its own.
pub fn row(
    language: &str,
    text: Option<&str>,
    navigation: &adw::NavigationView,
    app: App,
    folders: impl Fn() -> Vec<Folder> + 'static,
    more: impl Fn(&str) -> Option<Folder> + Clone + 'static,
) -> adw::ActionRow {
    let words = Words::new(language);
    let row = link(
        app,
        words.get("Title"),
        text.unwrap_or(words.get("Card")),
        "go-next-symbolic",
    );
    let (language, navigation) = (language.to_owned(), navigation.downgrade());
    row.connect_activated(move |_| {
        let screen = Rc::new(Screen {
            words: Words::new(&language),
            navigation: navigation.clone(),
            app,
            more: Box::new(more.clone()),
        });
        let folders = folders();
        let works = read(&folders, &screen.words);
        let title = screen.words.get("Title").to_owned();
        if works.is_empty() {
            push(&screen, &title, &missing(&screen, &folders));
        } else {
            let all = Rc::new(works);
            let first = all.iter().filter(|work| work.of.is_empty()).cloned();
            list_page(&screen, &title, first.collect(), &all, true);
        }
    });
    row
}

fn push(screen: &Screen, title: &str, content: &impl IsA<gtk::Widget>) {
    let view = adw::ToolbarView::new();
    view.add_top_bar(&adw::HeaderBar::new());
    view.set_content(Some(content));
    if let Some(navigation) = screen.navigation.upgrade() {
        navigation.push(&adw::NavigationPage::new(&view, title));
    }
}

fn missing(screen: &Screen, folders: &[Folder]) -> adw::StatusPage {
    let place = (folders.first()).map_or(String::new(), |folder| folder.path.display().to_string());
    adw::StatusPage::builder()
        .icon_name("dialog-information-symbolic")
        .title(screen.words.get("Missing_Title"))
        .description(glib::markup_escape_text(
            &screen.words.fill("Missing_Text", &place),
        ))
        .build()
}

// --- The list.

fn list_page(
    screen: &Rc<Screen>,
    title: &str,
    works: Vec<Rc<Work>>,
    all: &Rc<Vec<Rc<Work>>>,
    first: bool,
) {
    let store = gio::ListStore::new::<glib::BoxedAnyObject>();
    let fill = |store: &gio::ListStore, rows: Vec<Row>| {
        let rows: Vec<_> = rows.into_iter().map(glib::BoxedAnyObject::new).collect();
        store.splice(0, store.n_items(), &rows);
    };
    fill(&store, rows(&screen.words, &works, first, ""));

    // Only the rows in sight have widgets, however many works there are.
    let factory = gtk::SignalListItemFactory::new();
    factory.connect_bind({
        let screen = screen.clone();
        move |_, item| {
            let Some(item) = item.downcast_ref::<gtk::ListItem>() else {
                return;
            };
            let Some(row) = item.item().and_downcast::<glib::BoxedAnyObject>() else {
                return;
            };
            let row = row.borrow::<Row>();
            let opens = matches!(&*row, Row::Work(_));
            item.set_activatable(opens);
            item.set_focusable(opens);
            item.set_selectable(false);
            let (widget, spoken) = draw(&screen, &row);
            item.set_accessible_label(&spoken);
            item.set_child(Some(&widget));
        }
    });
    factory.connect_unbind(|_, item| {
        if let Some(item) = item.downcast_ref::<gtk::ListItem>() {
            item.set_child(None::<&gtk::Widget>);
        }
    });
    let list = gtk::ListView::builder()
        .model(&gtk::NoSelection::new(Some(store.clone())))
        .factory(&factory)
        .single_click_activate(true)
        .css_classes(["licences"])
        .build();
    list.update_property(&[gtk::accessible::Property::Label(title)]);
    list.connect_activate({
        let (screen, all) = (screen.clone(), all.clone());
        move |list, at| {
            let item = list.model().and_then(|model| model.item(at));
            let Some(row) = item.and_downcast::<glib::BoxedAnyObject>() else {
                return;
            };
            let row = row.borrow::<Row>();
            if let Row::Work(shown) = &*row {
                work_page(&screen, &shown.work, &all);
            }
        }
    });

    let search = gtk::SearchEntry::builder()
        .placeholder_text(screen.words.get("Search"))
        .hexpand(true)
        .build();
    search.update_property(&[gtk::accessible::Property::Label(screen.words.get("Search"))]);
    let found = gtk::Label::builder()
        .css_classes(["dim-label", "caption"])
        .visible(false)
        .build();
    search.connect_search_changed({
        let (screen, store, found) = (screen.clone(), store.clone(), found.clone());
        move |search| {
            let rows = rows(&screen.words, &works, first, &search.text());
            let count = (rows.iter())
                .filter(|row| matches!(row, Row::Work(_)))
                .count();
            let searches = !search.text().trim().is_empty();
            let text = match count {
                0 => screen.words.get("None").to_owned(),
                count => screen.words.fill("Found", &count.to_string()),
            };
            found.set_visible(searches);
            found.set_label(&text);
            fill(&store, rows);
            if searches {
                // The focus stays in the box, so a screen reader is told.
                (screen.app.announce)(search.upcast_ref(), &text);
            }
        }
    });
    let bar = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    bar.append(&search);
    bar.append(&found);
    let bar = adw::Clamp::builder()
        .maximum_size(WIDTH)
        .margin_start(12)
        .margin_end(12)
        .margin_top(6)
        .margin_bottom(6)
        .child(&bar)
        .build();
    let scrolled = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .vexpand(true)
        .child(
            &adw::ClampScrollable::builder()
                .maximum_size(WIDTH)
                .child(&list)
                .build(),
        )
        .build();
    let content = gtk::Box::new(gtk::Orientation::Vertical, 0);
    content.append(&bar);
    content.append(&scrolled);
    style(&list);
    push(screen, title, &content);
}

/// What the rows look like beyond libadwaita's own classes: the list has no background of its own, and a row is
/// as high as its card.
fn style(list: &gtk::ListView) {
    thread_local!(static DONE: RefCell<bool> = const { RefCell::new(false) });
    if DONE.replace(true) {
        return;
    }
    let css = gtk::CssProvider::new();
    css.load_from_string(
        "listview.licences { background: none; } \
         listview.licences > row { background: none; padding: 3px 12px; } \
         listview.licences > row:focus-visible { outline: none; } \
         listview.licences > row:focus-visible .card { outline: 2px solid @accent_color; outline-offset: -2px; }",
    );
    gtk::style_context_add_provider_for_display(
        &list.display(),
        &css,
        gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
    );
}

fn label(text: &str, classes: &[&str]) -> gtk::Label {
    gtk::Label::builder()
        .label(text)
        .css_classes(classes)
        .xalign(0.0)
        .wrap(true)
        .wrap_mode(gtk::pango::WrapMode::WordChar)
        .natural_wrap_mode(gtk::NaturalWrapMode::None)
        .build()
}

/// The widget of a row, and what a screen reader says of it.
fn draw(screen: &Screen, row: &Row) -> (gtk::Widget, String) {
    let words = |text: &str, classes: &[&str]| {
        let label = label("", classes);
        label.set_markup(&(screen.app.markup)(text));
        label
    };
    match row {
        Row::Thanks(text) => {
            let label = words(text, &["title-4"]);
            label.set_margin_top(12);
            label.set_margin_bottom(6);
            (label.upcast(), text.clone())
        }
        Row::Heading(text) => {
            let label = words(text, &["heading"]);
            label.set_margin_top(18);
            label.set_margin_bottom(3);
            (label.upcast(), text.clone())
        }
        Row::Nothing(text) => {
            let label = words(text, &["dim-label"]);
            label.set_margin_top(18);
            (label.upcast(), text.clone())
        }
        Row::Work(shown) => (draw_work(shown, screen.app.markup), shown.spoken.clone()),
    }
}

/// A card with the work's name, what it does, whose it is and its licence. All but the last are one label, as a list
/// makes two hundred rows at once.
fn draw_work(shown: &Shown, markup: fn(&str) -> String) -> gtk::Widget {
    let plain = |text: &str| glib::markup_escape_text(text).to_string();
    let small = |text: String| format!("\n<span size=\"smaller\" alpha=\"65%\">{text}</span>");
    let mut lines = if shown.large {
        format!(
            "<span size=\"x-large\" weight=\"bold\">{}</span>",
            plain(&shown.work.name)
        )
    } else {
        plain(&shown.work.name)
    };
    if !shown.work.version.is_empty() {
        let version = plain(&shown.work.version);
        lines += &format!("  <span size=\"smaller\" alpha=\"65%\">{version}</span>");
    }
    if !shown.detail.is_empty() {
        lines += &if shown.large {
            format!("\n{}", markup(&shown.detail))
        } else {
            small(markup(&shown.detail))
        };
    }
    if !shown.holders.is_empty() {
        lines += &small(plain(&shown.holders));
    }
    if shown.large {
        lines += &small(plain(&shown.licence));
    }
    let text = label("", &[]);
    text.set_markup(&lines);
    text.set_hexpand(true);
    if !shown.large {
        // A line for each, which a narrow window cuts: to find where hundreds of texts wrap takes GTK most of a
        // second. All of it is on the work's own page.
        text.set_wrap(false);
        text.set_ellipsize(gtk::pango::EllipsizeMode::End);
    }
    let margin = if shown.large { 18 } else { 12 };
    text.set_margin_start(18);
    text.set_margin_top(margin);
    text.set_margin_bottom(margin);
    let card = gtk::Box::builder()
        .spacing(18)
        .css_classes(["card", "activatable"])
        .build();
    card.append(&text);
    if !shown.large {
        let licence = label(&shown.licence, &["dim-label", "caption"]);
        licence.set_xalign(1.0);
        licence.set_justify(gtk::Justification::Right);
        licence.set_wrap(false);
        licence.set_ellipsize(gtk::pango::EllipsizeMode::End);
        licence.set_width_chars(8);
        licence.set_max_width_chars(36);
        card.append(&licence);
    }
    let next = gtk::Image::from_icon_name("go-next-symbolic");
    next.set_margin_end(18);
    card.append(&next);
    card.upcast()
}

// --- A work: the people first, then what it is under, and the texts last.

fn link(app: App, title: &str, text: &str, icon: &str) -> adw::ActionRow {
    let row = adw::ActionRow::builder()
        .title((app.markup)(title))
        .subtitle(glib::markup_escape_text(text))
        .activatable(true)
        .build();
    row.add_suffix(&gtk::Image::from_icon_name(icon));
    row
}

fn work_page(screen: &Rc<Screen>, work: &Rc<Work>, all: &Rc<Vec<Rc<Work>>>) {
    let words = &screen.words;
    let page = adw::PreferencesPage::new();
    let about: Vec<&str> = [&work.purpose, &work.about, &work.version]
        .into_iter()
        .map(String::as_str)
        .filter(|text| !text.is_empty())
        .collect();

    let facts = adw::PreferencesGroup::builder()
        .title(glib::markup_escape_text(&work.name))
        .description(glib::markup_escape_text(&about.join("\n")))
        .build();
    facts.add(&holders(screen, work));
    let fact = |title: &str, text: &str| {
        let row = adw::ActionRow::builder()
            .title((screen.app.markup)(title))
            .subtitle(glib::markup_escape_text(text))
            .subtitle_selectable(true)
            .css_classes(["property"])
            .build();
        facts.add(&row);
    };
    if !work.licence.is_empty() {
        fact(words.get("Licence"), &words.licence(&work.licence));
    }
    if !work.products.is_empty() {
        fact(&words.fill("In", &work.products.join(", ")), "");
    }
    if !work.changes.is_empty() {
        let text = format!("{}: {}", words.get("Changes"), work.changes);
        facts.add(&web(screen, words.get("Changed"), &text, &work.changes));
    }
    let more = (Some(work.more.as_str()).filter(|name| !name.is_empty()))
        .and_then(|name| (screen.more)(name))
        .filter(Folder::has_list);
    let parts = all.iter().filter(|one| one.of == work.id).count();
    if more.is_some() || parts > 0 {
        let mut title = words.get("Parts").to_owned();
        if more.is_none() {
            title += &format!(" ({parts})");
        }
        let row = link(screen.app, &title, "", "go-next-symbolic");
        let (screen, work, all) = (screen.clone(), work.clone(), all.clone());
        row.connect_activated(move |_| {
            let parts = match &more {
                Some(folder) => read(std::slice::from_ref(folder), &screen.words),
                None => (all.iter().filter(|one| one.of == work.id).cloned()).collect(),
            };
            list_page(&screen, &work.name, parts, &all, false);
        });
        facts.add(&row);
    }
    if !work.offer.is_empty() {
        fact(words.get("Offer"), &work.offer);
    }
    page.add(&facts);

    let links = adw::PreferencesGroup::new();
    for (key, address) in [
        ("Page", &work.page),
        ("Source", &work.source),
        ("People", &work.people),
    ] {
        if !address.is_empty() {
            links.add(&web(screen, words.get(key), address, address));
        }
    }
    page.add(&links);

    for (at, text) in work.texts.iter().enumerate() {
        let group = adw::PreferencesGroup::new();
        if at == 0 {
            group.set_title(&(screen.app.markup)(words.get("Texts")));
        }
        group.add(&text_card(screen, text));
        page.add(&group);
    }
    push(screen, &work.name, &page);
}

fn holders(screen: &Screen, work: &Rc<Work>) -> adw::ActionRow {
    let words = &screen.words;
    let few = (work.holders.iter().take(FIRST_HOLDERS).cloned()).collect::<Vec<_>>();
    let text = if few.is_empty() {
        words.get("Nobody").to_owned()
    } else {
        few.join("\n")
    };
    let row = adw::ActionRow::builder()
        .title((screen.app.markup)(words.get("Holders")))
        .subtitle(glib::markup_escape_text(&text))
        .subtitle_selectable(true)
        .css_classes(["property"])
        .build();
    if work.holders.len() > FIRST_HOLDERS {
        let all = gtk::Button::builder()
            .label(words.fill("All", &work.holders.len().to_string()))
            .valign(gtk::Align::End)
            .margin_bottom(12)
            .build();
        let (shown, work) = (row.downgrade(), work.clone());
        all.connect_clicked(move |all| {
            if let Some(row) = shown.upgrade() {
                row.set_subtitle(&glib::markup_escape_text(&work.holders.join("\n")));
                all.set_visible(false);
            }
        });
        row.add_suffix(&all);
    }
    row
}

/// A row that opens a page in the browser. The list has no other addresses than https ones.
fn web(screen: &Screen, title: &str, text: &str, address: &str) -> adw::ActionRow {
    let row = link(screen.app, title, text, "adw-external-link-symbolic");
    let address = address.to_owned();
    row.connect_activated(move |_| {
        if address.starts_with("https://") {
            // Without a program that opens pages nothing happens, and the address is in the row.
            let _ = gio::AppInfo::launch_default_for_uri(&address, None::<&gio::AppLaunchContext>);
        }
    });
    row
}

fn text_card(screen: &Rc<Screen>, text: &Text) -> gtk::Box {
    let words = text.read().unwrap_or_else(|why| why.to_string());
    let head = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    let title = label(&text.title, &["heading"]);
    title.set_hexpand(true);
    head.append(&title);
    let copy = gtk::Button::builder()
        .label(screen.words.get("Copy"))
        .valign(gtk::Align::Center)
        .build();
    let named = format!("{}, {}", screen.words.get("Copy"), text.title);
    copy.update_property(&[gtk::accessible::Property::Label(&named)]);
    head.append(&copy);

    let buffer = gtk::TextBuffer::new(None);
    buffer.set_text(&words);
    let shown = gtk::TextView::builder()
        .buffer(&buffer)
        .editable(false)
        .cursor_visible(true)
        .monospace(true)
        .wrap_mode(gtk::WrapMode::WordChar)
        .css_classes(["caption"])
        .accepts_tab(false)
        .build();
    shown.update_property(&[gtk::accessible::Property::Label(&text.title)]);
    copy.connect_clicked({
        let screen = screen.clone();
        move |copy| {
            copy.clipboard()
                .set_text(&buffer.text(&buffer.start_iter(), &buffer.end_iter(), true));
            copy.set_label(screen.words.get("Copied"));
            (screen.app.announce)(copy.upcast_ref(), screen.words.get("Copied"));
        }
    });
    let card = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .css_classes(["card"])
        .build();
    for widget in [head.upcast_ref::<gtk::Widget>(), shown.upcast_ref()] {
        widget.set_margin_start(18);
        widget.set_margin_end(18);
        widget.set_margin_top(12);
        widget.set_margin_bottom(12);
        card.append(widget);
    }
    // The card's own colour shows through.
    shown.add_css_class("inline");
    card
}
