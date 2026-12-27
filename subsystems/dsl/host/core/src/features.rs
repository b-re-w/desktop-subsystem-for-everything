//! The features of a distribution whose system comes in pieces: its packages. They come as they are used and go
//! when nobody uses them, by themselves or because the user says so ([`dsx_files::feature_book`]).
//!
//! What a feature is like is read from the distribution's files by whoever asks. Only who has the files changes
//! anything: DSL's service while it runs, for the kernel has them open then, and else the `dsl` command itself.
//!
//! What nobody uses is looked for as something happens: a distribution starts or ends, one of its programs
//! ends, something is installed or removed there, or the host's disk is full. For the days on which nothing
//! happens the host's own maintenance is asked for one run, as long as there is something that could go
//! ([`crate::maintenance`]).

use std::collections::BTreeSet;
use std::io::{self, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::time::{SystemTime, UNIX_EPOCH};

use dsl_integration_protocol::ChangeFeatures;
use dsx_files::bytes::Bytes;
use dsx_files::feature_book::{After, Book, Day, Row, State, Use, NAMED};
use dsx_files::file_write::replace;
use dsx_files::folder::Bringing;
use dsx_files::pieces::Pieces;
use serde_json::json;

use crate::install::{installed_now, size};
use crate::integration::opener;
use crate::lock::Lock;
use crate::running::Running;
use crate::{fetch, layout, maintenance, system_pieces};

/// Today, by the host's clock.
pub fn today() -> Day {
    let since = SystemTime::now().duration_since(UNIX_EPOCH);
    since.map_or(0, |since| (since.as_secs() / 86400) as Day)
}

/// A day as `2026-12-27`.
fn date(day: Day) -> String {
    let (year, month, day) = civil(day);
    format!("{year:04}-{month:02}-{day:02}")
}

/// The year, the month and the day of the month, of the calendar everybody uses.
pub(crate) fn civil(day: Day) -> (u32, u32, u32) {
    // Counted from the first of March of the year 0, in turns of 400 years, so that the day that some years
    // have more is a year's last.
    let days = day + 719_468;
    let (turn, day) = (days / 146_097, days % 146_097);
    let year = (day - day / 1460 + day / 36_524 - day / 146_096) / 365;
    let day = day - (365 * year + year / 4 - year / 100);
    let month = (5 * day + 2) / 153;
    let of_month = day - (153 * month + 2) / 5 + 1;
    let month = if month < 10 { month + 3 } else { month - 9 };
    (year + turn * 400 + u32::from(month <= 2), month, of_month)
}

/// Whether what nobody uses goes by itself, and after how many days.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Rule {
    is_on: bool,
    after: After,
}

/// The word before the days in the file of a rule that is off.
const NEVER: &str = "never";

impl Rule {
    fn read(text: &str) -> Self {
        let days = text.trim();
        let days = days.strip_prefix(NEVER).unwrap_or(days);
        let mut days = days.split_whitespace().map(str::parse);
        let after = match (days.next(), days.next()) {
            (Some(Ok(once)), Some(Ok(often))) => After { once, often },
            _ => After::default(),
        };
        let is_on = !text.trim().starts_with(NEVER);
        Self { is_on, after }
    }

    /// What the user chose for a distribution, or what holds without a choice.
    fn of(state: &Path, id: &str) -> Self {
        let text = std::fs::read_to_string(layout::features_after(state, id));
        Self::read(&text.unwrap_or_default())
    }

    fn text(&self) -> String {
        let never = if self.is_on { "" } else { "never " };
        format!("{never}{} {}", self.after.once, self.after.often)
    }
}

/// After how many days what nobody uses goes, or `None` when nothing goes by itself.
fn after(state: &Path, id: &str) -> Option<After> {
    let rule = Rule::of(state, id);
    let is_on = rule.is_on && !system_pieces::keeps_all(&layout::system(state, id));
    is_on.then_some(rule.after)
}

/// The setting that has all of a distribution be there and stay, for use without a connection.
const OFFLINE: &str = "offline";

/// The settings of the features, by the names that `dsl option` and the settings app have for them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Choice {
    Unused,
    Once,
    Often,
}

impl Choice {
    const ALL: [Self; 3] = [Self::Unused, Self::Once, Self::Often];

    fn name(self) -> &'static str {
        match self {
            Self::Unused => "unused-features",
            Self::Once => "days-once",
            Self::Often => "days-often",
        }
    }

    fn get(self, rule: &Rule) -> String {
        match self {
            Self::Unused => if rule.is_on { "on" } else { "off" }.to_owned(),
            Self::Once => rule.after.once.to_string(),
            Self::Often => rule.after.often.to_string(),
        }
    }

    /// Has it be `value`, or what it is without a choice for `None`.
    fn set(self, rule: &mut Rule, value: Option<&str>) -> Result<(), String> {
        let first = self.get(&Rule::read(""));
        let value = value.unwrap_or(&first);
        let days = value.parse::<u32>();
        let days = days.ok().filter(|days| *days <= MOST_DAYS);
        let days = || days.ok_or_else(|| format!("{value} is no number from 0 to {MOST_DAYS}"));
        match self {
            Self::Unused => {
                rule.is_on = match value {
                    "on" => true,
                    "off" => false,
                    _ => return Err(format!("{} is on or off", self.name())),
                }
            }
            Self::Once => rule.after.once = days()?,
            Self::Often => rule.after.often = days()?,
        }
        Ok(())
    }
}

/// A hundred years.
const MOST_DAYS: u32 = 36_500;

/// The settings of the features of a distribution that comes in pieces: the name, the value, and whether it is
/// a switch.
pub fn options(state: &Path, id: &str) -> Vec<(&'static str, String, bool)> {
    if !system_pieces::is_in_pieces(&layout::system(state, id)) {
        return Vec::new();
    }
    let rule = Rule::of(state, id);
    let one = |one: Choice| (one.name(), one.get(&rule), one == Choice::Unused);
    let all = system_pieces::keeps_all(&layout::system(state, id));
    let all = (OFFLINE, if all { "on" } else { "off" }.to_owned(), true);
    Choice::ALL.map(one).into_iter().chain([all]).collect()
}

/// Has the setting `name` be `value`, or what it is without a choice for `None`. `None` when it is none of the
/// features'.
pub fn set_option(
    state: &Path,
    id: &str,
    name: &str,
    value: Option<&str>,
) -> Option<Result<(), String>> {
    if name == OFFLINE {
        return Some(match value {
            Some("on") => keep_all(state, id),
            Some("off") | None => keep_all_no_more(state, id),
            _ => Err(format!("{OFFLINE} is on or off")),
        });
    }
    let choice = Choice::ALL.into_iter().find(|one| one.name() == name)?;
    let mut rule = Rule::of(state, id);
    let set = choice.set(&mut rule, value);
    Some(set.and_then(|()| choose(state, id, &rule)))
}

fn choose(state: &Path, id: &str, rule: &Rule) -> Result<(), String> {
    read_book(state, id)?;
    let path = layout::features_after(state, id);
    replace(&path, rule.text().as_bytes(), "new")
        .map_err(|why| format!("{}: {why}", path.display()))?;
    let asked = ChangeFeatures {
        tidy: true,
        ..ChangeFeatures::default()
    };
    change(state, id, asked).map(drop)
}

/// Has all of a distribution come and stay. The service brings it while it runs. Without one this program does, some
/// of it at a time, so that DSL can start in between.
fn keep_all(state: &Path, id: &str) -> Result<(), String> {
    let mut before = None;
    loop {
        let asked = ChangeFeatures {
            keep_all: true,
            ..ChangeFeatures::default()
        };
        if change(state, id, asked)? {
            println!("the rest comes while DSL runs");
            return Ok(());
        }
        let (here, whole) = read_book(state, id)?.progress();
        println!("{} of {} are on this computer", size(here), size(whole));
        if here == whole {
            return Ok(());
        }
        if before == Some(here) {
            println!("the rest comes when there is a connection and DSL runs");
            return Ok(());
        }
        before = Some(here);
    }
}

fn keep_all_no_more(state: &Path, id: &str) -> Result<(), String> {
    read_book(state, id)?;
    let asked = ChangeFeatures {
        keep_all_no_more: true,
        ..ChangeFeatures::default()
    };
    change(state, id, asked).map(drop)
}

/// How much is to come before the app `app` of a distribution can begin, when nothing of it is on this computer.
/// `None` for one that has some, and where all is not known to be so.
pub fn absent(state: &Path, id: &str, app: &str) -> Option<u64> {
    let book = system_pieces::book(&layout::system(state, id));
    book.ok()??.absent(app)
}

/// Who writes the file of the uses holds it: several threads of the service may.
static USES: Mutex<()> = Mutex::new(());

/// Changes when some features were used.
fn write_uses(
    system: &Path,
    features: &BTreeSet<u32>,
    change: impl Fn(&mut Use) -> bool,
) -> io::Result<()> {
    write_uses_of(system, features, |_, one| change(one))
}

/// The same, where the change is told which feature it is.
pub(crate) fn write_uses_of(
    system: &Path,
    features: &BTreeSet<u32>,
    change: impl Fn(u32, &mut Use) -> bool,
) -> io::Result<()> {
    let _one = USES.lock().unwrap_or_else(PoisonError::into_inner);
    let Some(&last) = features.last() else {
        return Ok(());
    };
    let mut file = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(system_pieces::uses_path(system))?;
    let mut bytes = Vec::new();
    io::Read::read_to_end(&mut file, &mut bytes)?;
    let mut uses = Use::read(&bytes, last as usize + 1);
    let mut is_new = false;
    for &feature in features {
        if change(feature, &mut uses[feature as usize]) {
            is_new = true;
            file.seek(SeekFrom::Start(u64::from(feature) * Use::LENGTH as u64))?;
            file.write_all(&uses[feature as usize].bytes())?;
        }
    }
    if is_new {
        system_pieces::tell_changed(system);
    }
    Ok(())
}

/// Who has the files of a distribution's system.
enum Files {
    /// This program, for as long as nothing of DSL's runs.
    Own(Box<Pieces>, Arc<dyn Bytes>),
    Brought(Arc<Bringing>),
}

impl Files {
    fn pieces(&self) -> &Pieces {
        match self {
            Files::Own(pieces, _) => pieces,
            Files::Brought(by) => by.pieces(),
        }
    }

    fn get(&self, these: &[u64]) -> io::Result<()> {
        let (pieces, from) = match self {
            Files::Own(pieces, from) => (pieces, from),
            Files::Brought(by) => return by.get_now(these),
        };
        let mut failed = None;
        pieces.bring(these, &**from, &mut |_, came| {
            if let (Err(why), true) = (came, failed.is_none()) {
                failed = Some(io::Error::new(why.kind(), why.to_string()));
            }
        });
        failed.map_or(Ok(()), Err)
    }

    /// As [`Bringing::leave`].
    fn leave(&self, these: &[u64], unused: bool) -> io::Result<()> {
        let pieces = match self {
            Files::Own(pieces, _) => pieces,
            Files::Brought(by) => return by.leave(these, unused).map(drop),
        };
        if unused {
            return pieces.leave_unused(these).map(drop);
        }
        let there = these.iter().filter(|&&piece| pieces.has(piece));
        there.into_iter().try_for_each(|&piece| pieces.leave(piece))
    }
}

/// The system of a distribution, for who has its files.
struct Store<'a> {
    state: &'a Path,
    id: &'a str,
    system: PathBuf,
    files: Files,
}

impl<'a> Store<'a> {
    fn brought(state: &'a Path, id: &'a str, by: Arc<Bringing>) -> Self {
        let (system, files) = (layout::system(state, id), Files::Brought(by));
        Self {
            state,
            id,
            system,
            files,
        }
    }

    /// `None` for a distribution that is there whole.
    fn own(state: &'a Path, id: &'a str) -> io::Result<Option<Self>> {
        let system = layout::system(state, id);
        let own = system_pieces::own(&system, &fetch::remote)?;
        Ok(own.map(|(pieces, from)| Self {
            state,
            id,
            system,
            files: Files::Own(Box::new(pieces), from),
        }))
    }

    fn book(&self) -> io::Result<Book> {
        let book = system_pieces::book(&self.system)?;
        book.ok_or_else(|| io::Error::other(whole(self.id)))
    }

    /// Has the features go, with what no feature has, and forgets when those were used of which nothing is left.
    fn leave(&self, book: &Book, these: &BTreeSet<u32>, unused: bool) -> io::Result<()> {
        if these.is_empty() {
            return Ok(());
        }
        self.files.leave(&book.pieces(these), unused)?;
        self.files.leave(&book.nobodys(), true)?;
        system_pieces::tell_changed(&self.system);
        let now = self.book()?;
        let gone = these.iter().copied().filter(|&one| !now.is_there(one));
        write_uses(&self.system, &gone.collect(), |one| {
            let roots = one.roots;
            let was = std::mem::replace(
                one,
                Use {
                    roots,
                    ..Use::default()
                },
            );
            was != *one
        })
    }

    fn numbers(&self, book: &Book, names: &[String]) -> Result<Vec<u32>, String> {
        let find = |name: &String| {
            let found = book.find(name);
            found.ok_or_else(|| format!("{} has no feature called {name}", self.id))
        };
        names.iter().map(find).collect()
    }

    fn change(&self, asked: &ChangeFeatures) -> Result<(), String> {
        let at = |why: io::Error| format!("{}: {why}", self.id);
        let book = self.book().map_err(at)?;
        let removes = asked.remove_unchosen || !asked.remove.is_empty();
        if removes && self.files.pieces().keeps_all() {
            return Err(format!(
                "all of {} is kept for use without the internet; `dsl option {} {OFFLINE} off` ends that",
                self.id, self.id
            ));
        }
        if asked.keep_all {
            self.keep_all().map_err(at)?;
        }
        if asked.keep_all_no_more {
            self.files.pieces().keep_all(false).map_err(at)?;
            // The days begin now of what came by this alone.
            self.tidy().map_err(at)?;
        }
        // Before anything is changed: a name that is wrong changes nothing.
        let (add, remove) = (
            self.numbers(&book, &asked.add)?,
            self.numbers(&book, &asked.remove)?,
        );
        if !add.is_empty() {
            // The user's from now on, also what does not come now.
            let all = book.all_pieces(&book.with_needs(&add));
            self.files.pieces().keep(&all, true).map_err(at)?;
            let named = add.iter().copied().collect();
            write_uses(&self.system, &named, |one| {
                one.roots & NAMED == 0 && {
                    one.roots |= NAMED;
                    true
                }
            })
            .map_err(at)?;
            self.files.get(&all).map_err(at)?;
        }
        if !remove.is_empty() {
            let mut free: BTreeSet<u32> = remove.iter().copied().collect();
            write_uses(&self.system, &free, |one| {
                std::mem::take(&mut one.roots) != 0
            })
            .map_err(at)?;
            // Nor is what came for them alone the user's choice any more.
            free.extend(self.book().map_err(at)?.kept_for_nothing());
            let own = book.all_pieces(&free);
            self.files.pieces().keep(&own, false).map_err(at)?;
            let book = self.book().map_err(at)?;
            self.leave(&book, &book.going_with(&remove), false)
                .map_err(at)?;
        }
        if asked.remove_unchosen {
            let book = self.book().map_err(at)?;
            self.leave(&book, &book.unchosen(), false).map_err(at)?;
        }
        if asked.tidy {
            self.tidy().map_err(at)?;
        }
        Ok(())
    }

    /// Has everything be kept, and what is not here come: later when somebody goes on bringing it, or some now.
    fn keep_all(&self) -> io::Result<()> {
        /// How many pieces come at a time: 64 MiB.
        const SOME: usize = 1024;
        self.files.pieces().keep_all(true)?;
        let pieces = self.files.pieces();
        if let Files::Brought(by) = &self.files {
            by.have(0..pieces.count());
            return Ok(());
        }
        let here = pieces.here();
        let absent = (0..pieces.count()).filter(|&piece| !here.has(piece));
        let absent: Vec<u64> = absent.take(SOME).collect();
        match self.files.get(&absent) {
            // It is set all the same, and what is left comes later.
            Err(why) if why.kind() == io::ErrorKind::NetworkUnreachable => Ok(()),
            done => done,
        }
    }

    /// Has go what nobody used for long.
    fn tidy(&self) -> io::Result<()> {
        let Some(after) = after(self.state, self.id) else {
            return Ok(());
        };
        let mut book = self.book()?;
        let unknown = book.unknown();
        if !unknown.is_empty() {
            // They came for another and nobody used them. Their days begin now.
            let today = today();
            write_uses(&self.system, &unknown.into_iter().collect(), |one| {
                one.on(today)
            })?;
            book = self.book()?;
        }
        let today = today();
        // What the guest was shown it may still read, which nobody hears of. So it is shown that no more some
        // days before it goes, and whoever reads it until then is heard of.
        let new = book.for_trial(today, after);
        let mut shown = BTreeSet::new();
        if let (Files::Brought(by), false) = (&self.files, new.is_empty()) {
            let pieces = by.rest_all(&book.pieces(&new))?;
            let was_shown = |one: &u32| {
                let own = book.feature(*one).pieces.clone();
                pieces.range(own).next().is_some()
            };
            shown.extend(new.iter().copied().filter(was_shown));
        }
        write_uses(&self.system, &new, |one| one.on_trial(today))?;
        let mut going = book.expired(today, after);
        // One whose trial began only today, as the computer was off before, has until tomorrow.
        let is_unread = |one: u32| new.contains(&one) && !shown.contains(&one);
        going.retain(|&one| is_unread(one) || book.was_on_trial(one, today));
        self.leave(&book, &going, true)?;
        // What a program has in its memory stayed, and is used.
        let now = self.book()?;
        let stay = going.into_iter().filter(|&one| now.is_there(one));
        write_uses(&self.system, &stay.collect(), |one| one.on(today))
    }

    /// Makes `bytes` of room with what nobody uses now, whenever that was used last. Whether it made any.
    fn make_room(&self, bytes: u64) -> io::Result<bool> {
        if self.files.pieces().keeps_all() {
            return Ok(false);
        }
        let book = self.book()?;
        let before = self.files.pieces().room();
        let made = || before.saturating_sub(self.files.pieces().room());
        // A program may have some of it in its memory, which stays. So one after the other goes until it is enough.
        for one in book.for_room() {
            if made() >= bytes {
                break;
            }
            self.leave(&book, &[one].into(), true)?;
        }
        if made() == 0 {
            self.files.leave(&book.nobodys(), true)?;
        }
        Ok(made() > 0)
    }
}

/// The next day on which something of any distribution is to go, or to be looked at before that. `None` when
/// nothing could go.
fn next_day(state: &Path) -> Option<Day> {
    let installed = installed_now(state).ok()?;
    let ends = installed.ids().iter().filter_map(|id| {
        let after = after(state, id)?;
        let book = system_pieces::book(&layout::system(state, id)).ok()??;
        book.next_day(after)
    });
    ends.min()
}

/// Has the host's maintenance run DSL's on the next day on which something goes, or never.
fn follow(state: &Path) {
    if let Err(why) = maintenance::follow(state, next_day(state)) {
        eprintln!("dsl: the host's maintenance is not asked: {why}");
    }
}

/// Looks after the features of a distribution whose files the service has.
struct Keeper {
    state: PathBuf,
    id: String,
    by: Weak<Bringing>,
    /// A thread is about to look for what nobody uses.
    looks: AtomicBool,
    /// Nothing goes by itself before this day.
    next: AtomicU32,
    /// The pieces that were used while the distribution started, and whether it does still.
    started: Mutex<(BTreeSet<u64>, bool)>,
}

impl Keeper {
    fn with<T>(&self, done: impl FnOnce(Store<'_>) -> io::Result<T>) -> Option<T> {
        let by = self.by.upgrade()?;
        let done = done(Store::brought(&self.state, &self.id, by));
        done.inspect_err(|why| eprintln!("dsl-hostd: the features of {}: {why}", self.id))
            .ok()
    }

    fn started(&self) -> MutexGuard<'_, (BTreeSet<u64>, bool)> {
        self.started.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn used(&self, pieces: &[u64]) {
        if let (used, true) = &mut *self.started() {
            used.extend(pieces);
        }
        self.with(|store| {
            let features = system_pieces::features_with(&store.system, pieces)?;
            let today = today();
            write_uses(&store.system, &features, |one| one.on(today))
        });
    }

    /// Something was used today for the first time: it may be the next that goes.
    fn has_new(&self) -> bool {
        let first = after(&self.state, &self.id).map(|after| after.first_day(today()));
        let next = self.next.load(Ordering::Relaxed);
        let is_sooner = first.is_some_and(|first| first < next);
        if let (Some(first), true) = (first, is_sooner) {
            self.next.store(first, Ordering::Relaxed);
        }
        is_sooner
    }

    /// Looks for what nobody uses, on a thread of its own, if any of it may go today, or to have the host asked
    /// for another day.
    fn look(self: &Arc<Self>, is_new: bool) {
        let is_due = is_new || today() >= self.next.load(Ordering::Relaxed);
        if !is_due || self.looks.swap(true, Ordering::AcqRel) {
            return;
        }
        let of = Arc::clone(self);
        let begun = std::thread::Builder::new()
            .name("unused features".into())
            .spawn(move || {
                of.looks.store(false, Ordering::Release);
                of.with(|store| store.tidy());
                let next = after(&of.state, &of.id).and_then(|after| {
                    let book = system_pieces::book(&layout::system(&of.state, &of.id));
                    book.ok()??.next_day(after)
                });
                of.next.store(next.unwrap_or(0), Ordering::Relaxed);
                follow(&of.state);
            });
        if begun.is_err() {
            self.looks.store(false, Ordering::Release);
        }
    }
}

/// What looks after the features of a distribution.
#[derive(Clone)]
pub struct Looks(Arc<Keeper>);

impl Looks {
    /// Looks for what nobody uses, on a thread of its own.
    pub fn look(&self) {
        self.0.look(false);
    }

    /// The distribution starts: what it uses from now on is what a start needs.
    pub fn starts(&self) {
        self.0.started().1 = true;
    }

    /// It is up.
    pub fn started(&self) {
        self.0.started().1 = false;
    }

    /// The pieces that its last starts used, once.
    pub fn take_started(&self) -> BTreeSet<u64> {
        std::mem::take(&mut self.0.started().0)
    }

    /// Makes `bytes` of room. Whether it made any.
    pub fn make_room(&self, bytes: u64) -> bool {
        let made = self.0.with(|store| store.make_room(bytes));
        made.unwrap_or(false)
    }
}

/// Looks after the features of the distribution `id`, whose pieces `by` brings, for as long as it does.
pub fn look_after(state: &Path, id: &str, by: &Arc<Bringing>) -> Looks {
    let keeper = Arc::new(Keeper {
        state: state.to_owned(),
        id: id.to_owned(),
        by: Arc::downgrade(by),
        looks: AtomicBool::new(false),
        next: AtomicU32::new(0),
        started: Mutex::default(),
    });
    by.on_used({
        let keeper = Arc::clone(&keeper);
        move |pieces| {
            keeper.used(pieces);
            keeper.look(keeper.has_new());
        }
    });
    Looks(keeper)
}

fn whole(id: &str) -> String {
    format!("{id} was installed whole: all of it is on this computer, and stays")
}

/// Changes the features of a distribution for who has its files: `by`, or this program.
pub fn change_here(
    state: &Path,
    id: &str,
    by: Option<Arc<Bringing>>,
    asked: &ChangeFeatures,
) -> Result<(), String> {
    let store = match by {
        Some(by) => Some(Store::brought(state, id, by)),
        None => Store::own(state, id).map_err(|why| format!("{id}: {why}"))?,
    };
    let done = store.ok_or_else(|| whole(id))?.change(asked);
    system_pieces::tell_changed(&layout::system(state, id));
    follow(state);
    done
}

/// Changes the features of a distribution, wherever DSL has them. Whether DSL's service did it.
fn change(state: &Path, id: &str, mut asked: ChangeFeatures) -> Result<bool, String> {
    if !installed_now(state)?.contains(id) {
        return Err(format!("{id} is not installed"));
    }
    asked.request = 1;
    id.clone_into(&mut asked.distribution);
    let starting = layout::starting(state);
    let at = |path: &Path, why: io::Error| format!("{}: {why}", path.display());
    let _nobody_starts_dsl = Lock::wait(&starting).map_err(|why| at(&starting, why))?;
    if opener::change_features(state, asked.clone())? {
        return Ok(true);
    }
    // The kernel of a service that ended may still have the files.
    let _nothing_runs = Running::wait(state).map_err(|why| at(state, why))?;
    change_here(state, id, None, &asked).map(|()| false)
}

/// Has go what nobody used for long, of every distribution: the host's maintenance runs this. It starts
/// nothing.
pub fn tidy(state: &Path) -> Result<(), String> {
    let mut problems = Vec::new();
    for id in installed_now(state)?.ids() {
        if !system_pieces::is_in_pieces(&layout::system(state, id)) {
            continue;
        }
        let asked = ChangeFeatures {
            tidy: true,
            ..ChangeFeatures::default()
        };
        problems.extend(change(state, id, asked).err());
    }
    // The run that was asked for is this one.
    maintenance::ran(state)?;
    follow(state);
    match problems.is_empty() {
        true => Ok(()),
        false => Err(problems.join("; ")),
    }
}

pub const USAGE: &str = "dsl features <id> [list] [--all] [--json] | \
     dsl features <id> add <name>... | dsl features <id> remove <name>...|--unchosen | \
     dsl features <id> after [<days> <days>|never]";

/// Does what the words after `dsl features` say, or gives `None` when they say nothing.
pub fn run(state: &Path, words: &[&str]) -> Option<Result<(), String>> {
    let (id, words) = match words {
        ["tidy"] => return Some(tidy(state)),
        [id, words @ ..] => (*id, words),
        [] => return None,
    };
    let names = |names: &[&str]| -> Option<Vec<String>> {
        let are_names = !names.is_empty() && names.iter().all(|name| !name.starts_with('-'));
        are_names.then(|| names.iter().map(|&name| name.to_owned()).collect())
    };
    Some(match words {
        ["add", add @ ..] => {
            let asked = ChangeFeatures {
                add: names(add)?,
                ..ChangeFeatures::default()
            };
            changed(state, id, asked)
        }
        ["remove", "--unchosen"] => {
            let asked = ChangeFeatures {
                remove_unchosen: true,
                ..ChangeFeatures::default()
            };
            changed(state, id, asked)
        }
        ["remove", remove @ ..] => {
            let asked = ChangeFeatures {
                remove: names(remove)?,
                ..ChangeFeatures::default()
            };
            changed(state, id, asked)
        }
        ["after"] => read_book(state, id).map(|_| match after(state, id) {
            Some(days) => println!(
                "what was used on one day goes after {} days, and what was used on several after {}",
                days.once, days.often
            ),
            None => println!("nothing goes by itself"),
        }),
        ["after", days @ ..] => {
            let mut rule = Rule::of(state, id);
            let set = match days {
                [never] if *never == NEVER => Choice::Unused.set(&mut rule, Some("off")),
                [once, often] => {
                    rule.is_on = true;
                    let once = Choice::Once.set(&mut rule, Some(once));
                    once.and_then(|()| Choice::Often.set(&mut rule, Some(often)))
                }
                _ => return None,
            };
            set.and_then(|()| choose(state, id, &rule))
        }
        words => {
            let (mut all, mut as_json) = (false, false);
            for word in words.strip_prefix(&["list"]).unwrap_or(words) {
                match *word {
                    "--all" => all = true,
                    "--json" => as_json = true,
                    _ => return None,
                }
            }
            list(state, id, all, as_json)
        }
    })
}

fn read_book(state: &Path, id: &str) -> Result<Book, String> {
    if !installed_now(state)?.contains(id) {
        return Err(format!("{id} is not installed"));
    }
    let book = system_pieces::book(&layout::system(state, id));
    book.map_err(|why| format!("{id}: {why}"))?
        .ok_or_else(|| whole(id))
}

/// How much of the host's disk the system of a distribution takes, as its features say it.
fn total(book: &Book) -> u64 {
    let (first, nobodys) = book.rest();
    let sizes = book.rows().into_iter().map(|row| row.size);
    first + nobodys + sizes.sum::<u64>()
}

fn changed(state: &Path, id: &str, asked: ChangeFeatures) -> Result<(), String> {
    let removed = asked.remove.clone();
    let before = total(&read_book(state, id)?);
    change(state, id, asked)?;
    let book = read_book(state, id)?;
    let now = total(&book);
    match now >= before {
        true => println!("{} came", size(now - before)),
        false => println!("{} of the disk came back", size(before - now)),
    }
    let left = removed.iter().filter_map(|name| book.find(name));
    for one in left.filter(|&one| book.is_there(one)) {
        println!(
            "a part of {} is in use now and stays",
            book.feature(one).name
        );
    }
    Ok(())
}

fn word(state: State) -> &'static str {
    match state {
        State::None => "none",
        State::AsUsed => "as used",
        State::All => "all",
        State::Always => "always",
    }
}

/// What a list says of the features: every one when `all`, or those that take room.
pub fn json(book: &Book, all: bool) -> serde_json::Value {
    let one = |row: &Row| {
        json!({
            "name": row.name,
            "state": word(row.state),
            "chosen": row.chosen,
            "size": row.size,
            "frees": row.frees,
            "comes": row.comes,
            "last_used": row.last.map(date),
        })
    };
    let (first, nobodys) = book.rest();
    let rows = book.rows();
    let rows = rows.iter().filter(|row| all || row.size > 0);
    json!({
        "always": first,
        "shared": nobodys,
        "features": rows.map(one).collect::<Vec<_>>(),
    })
}

/// What the settings app shows of a distribution's features, or null for one that is there whole.
pub fn shown(state: &Path, id: &str) -> serde_json::Value {
    let book = system_pieces::book(&layout::system(state, id));
    let book = book.unwrap_or_else(|why| {
        eprintln!("dsl: the features of {id}: {why}");
        None
    });
    let Some(book) = book else {
        return serde_json::Value::Null;
    };
    let options = options(state, id).into_iter();
    // That one has a row of its own, with how much there is to come.
    let options = options
        .filter(|(name, ..)| *name != OFFLINE)
        .map(|(name, value, switch)| json!({ "name": name, "switch": switch, "value": value }));
    let mut shown = json(&book, true);
    shown["options"] = options.collect();
    let (here, whole) = book.progress();
    let is_on = system_pieces::keeps_all(&layout::system(state, id));
    for one in shown["features"].as_array_mut().into_iter().flatten() {
        // Nobody has it go before that ends.
        if is_on && one["size"] != 0 {
            one["state"] = word(State::Always).into();
        }
    }
    shown["offline"] = json!({ "on": is_on, "here": here, "whole": whole });
    shown
}

fn list(state: &Path, id: &str, all: bool, as_json: bool) -> Result<(), String> {
    let book = read_book(state, id)?;
    if as_json {
        println!("{}", json(&book, all));
        return Ok(());
    }
    println!(
        "{:<32} {:<8} {:>9} {:>9}  {:<10}",
        "FEATURE", "STATE", "SIZE", "FREES", "LAST USED"
    );
    for row in book.rows() {
        if !all && row.size == 0 {
            continue;
        }
        println!(
            "{:<32} {:<8} {:>9} {:>9}  {:<10}{}",
            row.name,
            word(row.state),
            size(row.size),
            size(row.frees),
            row.last.map(date).unwrap_or_default(),
            if row.chosen { "  chosen" } else { "" }
        );
    }
    let (first, nobodys) = book.rest();
    println!(
        "{:<32} {:<8} {:>9}",
        "(what it starts with)",
        "always",
        size(first)
    );
    println!(
        "{:<32} {:<8} {:>9}",
        "(of no feature)",
        "as used",
        size(nobodys)
    );
    println!("{:<41} {:>9}", "(all)", size(total(&book)));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn x_fr38_a_day_is_told_as_a_date() {
        for (day, text) in [
            (0, "1970-01-01"),
            (59, "1970-03-01"),
            (11_016, "2000-02-29"),
            (19_782, "2024-02-29"),
            (20_814, "2026-12-27"),
            (47_540, "2100-02-28"),
            (47_541, "2100-03-01"),
        ] {
            assert_eq!(date(day), text);
        }
        assert!(today() > 20_000);
    }

    #[test]
    fn x_fr38_the_user_says_after_how_many_days() {
        let mut rule = Rule::read("");
        assert_eq!(rule, Rule::read("soon"));
        assert_eq!(rule.after, After { once: 7, often: 30 });
        assert_eq!(rule.after, After::default());
        Choice::Often.set(&mut rule, Some("90")).unwrap();
        Choice::Unused.set(&mut rule, Some("off")).unwrap();
        for wrong in ["", "-1", "soon", "36501"] {
            assert!(Choice::Once.set(&mut rule, Some(wrong)).is_err());
        }
        assert!(Choice::Unused.set(&mut rule, Some("7")).is_err());
        assert!(!rule.is_on);
        // The days are kept for when it is turned on again.
        assert_eq!(rule.after, After { once: 7, often: 90 });
        assert_eq!(Rule::read(&rule.text()), rule);
        Choice::Unused.set(&mut rule, None).unwrap();
        Choice::Often.set(&mut rule, None).unwrap();
        assert_eq!(Rule::read(&rule.text()), Rule::read(""));
    }
}
