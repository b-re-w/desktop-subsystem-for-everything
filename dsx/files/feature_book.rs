//! What a guest's features are like now, and which of them go ([`crate::features`]).
//!
//! A feature that came by itself goes once nobody used it for some days ([`After`]), or when the host's disk is
//! full, the one first that was not used for longest. One that the user chose never does, nor one that a
//! feature needs which stays. What the guest starts with is no feature's to give: it stays whatever goes.
//!
//! A use is told as a piece is shown to the guest first and as a program ends that had it in its memory. A guest
//! that runs for long may read a piece every day which was shown long ago, and nobody hears of it. So some days
//! before a feature's last its pieces are shown no more, and it is on trial ([`Book::for_trial`]): whoever reads
//! one has it shown anew, and that is told. Its last day stays as it was.
//!
//! Everything here is worked out from what the files say, when somebody asks for it or something happened.

use std::collections::BTreeSet;
use std::io;
use std::ops::Range;

use crate::bytes::Bytes;
use crate::features::{Feature, Features};
use crate::pieces::{place, Here};

/// A day, counted from the first of 1970.
pub type Day = u32;

/// How many days a trial lasts at the most. One that goes after few days is on trial for half of them.
const TRIAL_DAYS: u32 = 7;

/// When a feature was used: the last day, and on how many days, of which more than two are as two.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Use {
    /// 0 when it was not since it came.
    pub last: Day,
    pub days: u32,
    /// The day since which its pieces are shown to nobody who did not ask for them anew. 0 when it is not on
    /// trial.
    pub trial: Day,
    /// Why the user has it, also when it is not there: [`NAMED`] and [`NEEDED`]. What such a feature needs is kept
    /// with it, and for no longer.
    pub roots: u32,
}

/// The user named the feature.
pub const NAMED: u32 = 1;
/// Something that the user installed beside the features needs it.
pub const NEEDED: u32 = 2;

impl Use {
    /// How long one is in its file.
    pub const LENGTH: usize = 8;

    /// Its pieces are shown no more since `day`.
    pub fn on_trial(&mut self, day: Day) -> bool {
        self.trial = day;
        true
    }

    /// It is used on `day`. Whether that is news.
    pub fn on(&mut self, day: Day) -> bool {
        let was_on_trial = std::mem::take(&mut self.trial) > 0;
        if self.last >= day {
            return was_on_trial;
        }
        self.days = if self.last == 0 { 1 } else { 2 };
        self.last = day;
        true
    }

    pub fn bytes(self) -> [u8; Self::LENGTH] {
        // All fit in one word: a day has 24 bits until the year 47000.
        let days = self.days | self.roots << 6 | self.trial << 8;
        let both = [self.last.to_le_bytes(), days.to_le_bytes()].concat();
        both.try_into().unwrap_or_default()
    }

    /// The uses of `count` features in what their file holds. What it says nothing of was not used.
    pub fn read(bytes: &[u8], count: usize) -> Vec<Self> {
        let word = |bytes: &[u8]| {
            let word = bytes.first_chunk().copied().unwrap_or_default();
            u32::from_le_bytes(word)
        };
        let known = bytes.chunks_exact(Self::LENGTH).map(|one| Self {
            last: word(one),
            days: word(&one[4..]) & 0x3f,
            roots: word(&one[4..]) >> 6 & 3,
            trial: word(&one[4..]) >> 8,
        });
        known
            .chain(std::iter::repeat(Self::default()))
            .take(count)
            .collect()
    }
}

/// After how many days without a use a feature goes that came by itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct After {
    /// One that was used on one day alone.
    pub once: u32,
    /// One that was used on several.
    pub often: u32,
}

impl Default for After {
    fn default() -> Self {
        Self { once: 7, often: 30 }
    }
}

/// How long the trial is of a feature that goes after `days`.
fn trial_of(days: u32) -> u32 {
    TRIAL_DAYS.min(days.div_ceil(2))
}

impl After {
    /// The first day on which there may be something to do for what is used today.
    pub fn first_day(&self, today: Day) -> Day {
        let first = |days: u32| today.saturating_add(days - trial_of(days));
        first(self.once).min(first(self.often))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    /// Nothing of it is there.
    None,
    /// What was used of it is there, and what came with that.
    AsUsed,
    /// The user has all of it.
    All,
    /// The guest starts with it, and nothing of it could go.
    Always,
}

/// How a feature is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub feature: u32,
    pub name: String,
    pub state: State,
    /// The user chose it, so it does not go by itself.
    pub chosen: bool,
    /// How much of the disk is its own, without what the guest starts with.
    pub size: u64,
    /// How much comes back when the user removes it: with it goes what only it needs.
    pub frees: u64,
    /// How much comes when the user adds it: what is not there of it and of what it needs.
    pub comes: u64,
    /// The last day it was used, when that is known.
    pub last: Option<Day>,
}

/// When a feature goes that nobody uses.
struct End {
    feature: u32,
    goes: Day,
    trial: Day,
    /// [`Use::trial`]
    on_trial: Day,
}

/// All features, what is there of them, and when they were used.
pub struct Book {
    features: Vec<Feature>,
    here: Here,
    kept: Here,
    /// The pieces that the guest starts with.
    first: Here,
    uses: Vec<Use>,
    length: u64,
}

impl Book {
    /// `first` are the pieces that the guest starts with, and `uses` what the file of the uses holds. The file
    /// is `length` bytes long.
    pub fn open<B: Bytes>(
        list: &Features<B>,
        (here, kept): (Here, Here),
        first: Here,
        uses: &[u8],
        length: u64,
    ) -> io::Result<Self> {
        let features: Vec<Feature> = (0..list.count())
            .map(|number| list.get(number))
            .collect::<io::Result<_>>()?;
        Ok(Self {
            uses: Use::read(uses, features.len()),
            features,
            here,
            kept,
            first,
            length,
        })
    }

    /// How many features there are.
    pub fn count(&self) -> u32 {
        self.features.len() as u32
    }

    pub fn feature(&self, number: u32) -> &Feature {
        &self.features[number as usize]
    }

    pub fn find(&self, name: &str) -> Option<u32> {
        let at = self.features.iter().position(|one| one.name == name);
        at.map(|at| at as u32)
    }

    /// The feature that has an app of the guest's menu.
    pub fn find_app(&self, app: &str) -> Option<u32> {
        let has = |one: &Feature| one.apps.iter().any(|own| own == app);
        let at = self.features.iter().position(has);
        at.map(|at| at as u32)
    }

    /// How much comes when a feature does: what is not there of it and of what it needs.
    pub fn comes(&self, number: u32) -> u64 {
        let needs = self.with_needs(&[number]);
        let absent = needs.iter().flat_map(|&one| self.own(one));
        self.size(absent.filter(|&piece| !self.here.has(piece)))
    }

    /// How much is to come before an app can begin, of which nothing is there. `None` for one that has some of
    /// it, or that is no feature's.
    pub fn absent(&self, app: &str) -> Option<u64> {
        let feature = self.find_app(app)?;
        let has_none = !self.is_there(feature) && self.own(feature).next().is_some();
        has_none.then(|| self.comes(feature))
    }

    /// How much of the file is there, and how long it is.
    pub fn progress(&self) -> (u64, u64) {
        let there = (0..crate::pieces::count(self.length)).filter(|&piece| self.here.has(piece));
        (self.size(there), self.length)
    }

    fn all(&self) -> Range<u32> {
        0..self.features.len() as u32
    }

    /// The pieces that are a feature's to give.
    fn own(&self, number: u32) -> impl Iterator<Item = u64> + '_ {
        let pieces = self.feature(number).pieces.clone();
        pieces.filter(|&piece| !self.first.has(piece))
    }

    fn there(&self, number: u32) -> impl Iterator<Item = u64> + '_ {
        self.own(number).filter(|&piece| self.here.has(piece))
    }

    /// Whether anything of a feature is there that could go.
    pub fn is_there(&self, number: u32) -> bool {
        self.there(number).next().is_some()
    }

    /// Whether the user chose it. One without a piece of its own is chosen with what it needs, and says nothing.
    fn is_chosen(&self, number: u32) -> bool {
        let mut own = self.own(number).peekable();
        own.peek().is_some() && own.all(|piece| self.kept.has(piece))
    }

    fn size(&self, pieces: impl Iterator<Item = u64>) -> u64 {
        let places = pieces.map(|piece| place(piece, self.length));
        places.map(|place| place.end - place.start).sum()
    }

    /// Those that are kept for nothing that the user has any more: they came for one that was removed since.
    pub fn kept_for_nothing(&self) -> BTreeSet<u32> {
        let roots = self.all().filter(|&one| self.uses[one as usize].roots != 0);
        let roots: Vec<u32> = roots.collect();
        let kept = self.with_needs(&roots);
        let chosen = self.all().filter(|&one| self.is_chosen(one));
        chosen.filter(|one| !kept.contains(one)).collect()
    }

    /// `these`, and all that they need, however far.
    pub fn with_needs(&self, these: &[u32]) -> BTreeSet<u32> {
        let mut all = BTreeSet::new();
        let mut left = these.to_vec();
        while let Some(next) = left.pop() {
            if (next as usize) < self.features.len() && all.insert(next) {
                left.extend(&self.feature(next).needs);
            }
        }
        all
    }

    /// Which features go when the user removes `these`: those that came for them alone go too. One that the
    /// user chose stays, and one that another needs which is there.
    pub fn going_with(&self, these: &[u32]) -> BTreeSet<u32> {
        let mut going: BTreeSet<u32> = these.iter().copied().collect();
        let mut may_go: BTreeSet<u32> = (self.with_needs(these).into_iter())
            .filter(|one| !going.contains(one) && !self.is_chosen(*one))
            .collect();
        // Each that somebody needs who stays is one who stays, and so on.
        loop {
            let stays: Vec<u32> = (self.all())
                .filter(|one| !going.contains(one) && !may_go.contains(one))
                .filter(|&one| self.is_there(one))
                .collect();
            let needed = self.with_needs(&stays);
            let before = may_go.len();
            may_go.retain(|one| !needed.contains(one));
            if may_go.len() == before {
                break;
            }
        }
        going.append(&mut may_go);
        going
    }

    /// The pieces that are there of `these`, but for what the guest starts with.
    pub fn pieces(&self, these: &BTreeSet<u32>) -> Vec<u64> {
        these.iter().flat_map(|&one| self.there(one)).collect()
    }

    /// The pieces that are a feature's to give, of all of `these`.
    pub fn all_pieces(&self, these: &BTreeSet<u32>) -> Vec<u64> {
        these.iter().flat_map(|&one| self.own(one)).collect()
    }

    /// Every feature that came by itself and is there.
    pub fn unchosen(&self) -> BTreeSet<u32> {
        let all = self.all().filter(|&one| self.is_there(one));
        all.filter(|&one| !self.is_chosen(one)).collect()
    }

    /// When a feature was used last, or one that needs it: the day, and whether that was on several. `None`
    /// for one that the user chose or that a chosen one needs.
    fn uses_with_needs(&self) -> Vec<Option<Use>> {
        let mut uses: Vec<Option<Use>> = self.uses.iter().copied().map(Some).collect();
        for one in self.all().filter(|&one| self.is_there(one)) {
            let own = (!self.is_chosen(one)).then(|| self.uses[one as usize]);
            for need in self.with_needs(&[one]) {
                let of = &mut uses[need as usize];
                *of = match (*of, own) {
                    (Some(of), Some(own)) => Some(Use {
                        last: of.last.max(own.last),
                        days: of.days.max(own.days),
                        // Each has a trial of its own.
                        trial: of.trial,
                        roots: of.roots,
                    }),
                    _ => None,
                };
            }
        }
        uses
    }

    /// Each feature that would go by itself: the day on which it goes, and the first of its trial.
    fn ends(&self, after: After) -> Vec<End> {
        let uses = self.uses_with_needs();
        let end = |one: u32| {
            let of = uses[one as usize]?;
            let days = if of.days > 1 { after.often } else { after.once };
            Some(End {
                feature: one,
                goes: of.last.saturating_add(days),
                trial: of.last.saturating_add(days - trial_of(days)),
                on_trial: of.trial,
            })
        };
        self.unchosen().into_iter().filter_map(end).collect()
    }

    /// Those that nobody used for as long as `after` says. One of which no use is known is not among them
    /// before [`Book::unknown`] was noted.
    pub fn expired(&self, today: Day, after: After) -> BTreeSet<u32> {
        let ends = self.ends(after).into_iter();
        let ends = ends.filter(|end| end.goes <= today);
        ends.map(|end| end.feature).collect()
    }

    /// Those whose trial begins today, or should have.
    pub fn for_trial(&self, today: Day, after: After) -> BTreeSet<u32> {
        let ends = self.ends(after).into_iter();
        let ends = ends.filter(|end| end.trial <= today && end.on_trial == 0);
        ends.map(|end| end.feature).collect()
    }

    /// Whether a feature is on trial since a day before `today`, so that who reads it every day was heard of.
    pub fn was_on_trial(&self, number: u32, today: Day) -> bool {
        let trial = self.uses[number as usize].trial;
        trial > 0 && trial < today
    }

    /// The next day on which there is something to do: a trial begins or a feature goes.
    pub fn next_day(&self, after: After) -> Option<Day> {
        let day = |end: End| match end.on_trial {
            0 => end.trial,
            since => end.goes.max(since + 1),
        };
        self.ends(after).into_iter().map(day).min()
    }

    /// Those that are there and of which no use is known: they came for another.
    pub fn unknown(&self) -> Vec<u32> {
        let all = self.all().filter(|&one| self.uses[one as usize].last == 0);
        all.filter(|&one| self.is_there(one)).collect()
    }

    /// Those that could go for room on a full disk, the longest unused first, whatever day it is.
    pub fn for_room(&self) -> Vec<u32> {
        let uses = self.uses_with_needs();
        let last = |one: u32| Some((uses[one as usize]?.last, one));
        let mut all: Vec<_> = self.unchosen().into_iter().filter_map(last).collect();
        all.sort_unstable();
        all.into_iter().map(|(_, one)| one).collect()
    }

    /// How each feature is that has a piece, in the order of their names.
    pub fn rows(&self) -> Vec<Row> {
        let row = |number: u32| {
            let feature = self.feature(number);
            let (all, there) = (self.own(number).count(), self.there(number).count());
            let chosen = self.is_chosen(number);
            let state = match (all, there) {
                (0, _) => State::Always,
                (_, 0) => State::None,
                (all, there) if chosen && all == there => State::All,
                _ => State::AsUsed,
            };
            let going = match there {
                0 => Vec::new(),
                _ => self.pieces(&self.going_with(&[number])),
            };
            let last = self.uses[number as usize].last;
            Row {
                feature: number,
                name: feature.name.clone(),
                state,
                chosen,
                size: self.size(self.there(number)),
                frees: self.size(going.into_iter()),
                comes: self.comes(number),
                last: (last > 0 && there > 0).then_some(last),
            }
        };
        let some = self
            .all()
            .filter(|&one| !self.feature(one).pieces.is_empty());
        let mut rows: Vec<Row> = some.map(row).collect();
        rows.sort_by(|one, other| one.name.cmp(&other.name));
        rows
    }

    /// The pieces that are there of what no feature has, but for what the guest starts with. Nobody's list
    /// has them, so they go with whatever goes, unless a program has them.
    pub fn nobodys(&self) -> Vec<u64> {
        let count = crate::pieces::count(self.length);
        let mut of_some = Here::none(count);
        for one in &self.features {
            for piece in one.pieces.clone() {
                of_some.set(piece, true);
            }
        }
        let here = (0..count).filter(|&piece| self.here.has(piece));
        here.filter(|&piece| !self.first.has(piece) && !of_some.has(piece))
            .collect()
    }

    /// How much is there of what the guest starts with, and of what no feature has. With the sizes of all
    /// [`Book::rows`] that is what the file takes on the disk.
    pub fn rest(&self) -> (u64, u64) {
        let count = crate::pieces::count(self.length);
        let first = (0..count).filter(|&piece| self.here.has(piece) && self.first.has(piece));
        (self.size(first), self.size(self.nobodys().into_iter()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::features::{bytes, Places};
    use crate::pieces::PIECE;

    /// `editor` and `viewer` need `shared`, `viewer` also `tables`. `shell` is what the guest starts with, and
    /// a piece of its own.
    const NAMES: [&str; 5] = ["editor", "shared", "shell", "tables", "viewer"];
    const EDITOR: u32 = 0;
    const SHARED: u32 = 1;
    const TABLES: u32 = 3;
    const VIEWER: u32 = 4;

    fn used(last: Day, days: u32) -> Use {
        Use {
            last,
            days,
            trial: 0,
            roots: 0,
        }
    }

    struct Now {
        here: Vec<u64>,
        kept: Vec<u64>,
        uses: [(Day, u32); 5],
    }

    /// Each has two pieces, from piece 2 on. The file ends 100 bytes into its last piece, which nobody has.
    fn book(now: &Now) -> Book {
        let needs: [&[u32]; 5] = [&[SHARED], &[], &[], &[], &[SHARED, TABLES]];
        let features: Vec<Feature> = (0u64..)
            .zip(NAMES.iter().zip(needs))
            .map(|(at, (name, needs))| Feature {
                name: (*name).into(),
                pieces: 2 + at * 2..4 + at * 2,
                needs: needs.to_vec(),
                apps: vec![format!("org.{name}")],
            })
            .collect();
        let list = Features::open(bytes(&features, &Places::default()).unwrap()).unwrap();
        let marks = |pieces: &[u64]| {
            let mut marks = Here::none(13);
            for &piece in pieces {
                marks.set(piece, true);
            }
            marks
        };
        let uses = now.uses.map(|(last, days)| used(last, days).bytes());
        // The first piece of the shell is one the guest starts with.
        let first = marks(&[0, 6]);
        let both = (marks(&now.here), marks(&now.kept));
        Book::open(&list, both, first, &uses.concat(), 12 * PIECE + 100).unwrap()
    }

    fn all_here() -> Now {
        Now {
            here: (0..13).collect(),
            kept: vec![0, 6],
            uses: [(100, 1), (0, 0), (100, 1), (0, 0), (90, 2)],
        }
    }

    #[test]
    fn x_fr38_what_two_need_goes_with_the_last_of_them() {
        let mut now = all_here();
        assert_eq!(book(&now).going_with(&[EDITOR]), [EDITOR].into());
        assert_eq!(book(&now).going_with(&[VIEWER]), [TABLES, VIEWER].into());
        assert_eq!(
            book(&now).going_with(&[EDITOR, VIEWER]),
            [EDITOR, SHARED, TABLES, VIEWER].into()
        );
        // Once the viewer went.
        now.here.retain(|piece| !(8..12).contains(piece));
        assert_eq!(book(&now).going_with(&[EDITOR]), [EDITOR, SHARED].into());
        // But for one that the user chose.
        now.kept.extend([4, 5]);
        assert_eq!(book(&now).going_with(&[EDITOR]), [EDITOR].into());
    }

    #[test]
    fn x_fr38_one_goes_by_itself_after_its_days_and_never_when_it_was_chosen() {
        let after = After::default();
        let mut now = all_here();
        let shell = 2;
        // The editor and the shell were used once, on day 100. The viewer was on several, and what it needs is
        // as it is.
        assert_eq!(book(&now).expired(106, after), [].into());
        assert_eq!(book(&now).next_day(after), Some(103));
        assert_eq!(book(&now).expired(107, after), [EDITOR, shell].into());
        assert_eq!(book(&now).expired(119, after), [EDITOR, shell].into());
        // The shared one was used with the editor, on the later day, and is one of several.
        let gone = book(&now).expired(120, after);
        assert_eq!(gone, [EDITOR, shell, TABLES, VIEWER].into());
        assert_eq!(book(&now).expired(130, after).len(), 5);
        // What the user chose stays for ever, with what it needs, also when the disk is full.
        now.kept.extend([2, 3]);
        let gone = book(&now).expired(Day::MAX, after);
        assert_eq!(gone, [shell, TABLES, VIEWER].into());
        let all: BTreeSet<u32> = book(&now).for_room().into_iter().collect();
        assert_eq!(all, gone);
        now.kept = (0..13).collect();
        assert_eq!(book(&now).next_day(after), None);
        assert_eq!(book(&now).for_room(), []);
    }

    #[test]
    fn x_fr38_what_came_for_a_feature_is_kept_no_longer_than_that() {
        let mut now = all_here();
        now.kept.extend(2..12);
        let mut book = book(&now);
        // The user named the viewer, and something else of theirs needs the shell.
        book.uses[VIEWER as usize].roots = NAMED;
        book.uses[2].roots = NEEDED;
        assert_eq!(book.kept_for_nothing(), [EDITOR].into());
        let named = book.uses[VIEWER as usize];
        assert_eq!(Use::read(&named.bytes(), 1), [named]);
        book.uses[VIEWER as usize].roots = 0;
        let left = book.kept_for_nothing();
        assert_eq!(left, [EDITOR, SHARED, TABLES, VIEWER].into());
    }

    #[test]
    fn x_fr38_for_room_the_longest_unused_go_first() {
        let book = book(&all_here());
        assert_eq!(book.for_room(), [TABLES, VIEWER, EDITOR, SHARED, 2]);
        assert_eq!(book.unknown(), [SHARED, TABLES]);
    }

    #[test]
    fn x_fr38_the_sizes_are_all_that_is_on_the_disk() {
        let mut now = all_here();
        now.here = vec![0, 1, 2, 4, 5, 6, 7, 12];
        now.kept = vec![0, 6, 4, 5];
        let book = book(&now);
        let rows = book.rows();
        let names: Vec<_> = rows.iter().map(|row| row.name.as_str()).collect();
        assert_eq!(names, NAMES);
        let states: Vec<_> = rows.iter().map(|row| row.state).collect();
        let none = State::None;
        assert_eq!(
            states,
            [State::AsUsed, State::All, State::AsUsed, none, none]
        );
        assert_eq!(rows[0].size, PIECE);
        assert_eq!(rows[2].size, PIECE, "without what the guest starts with");
        assert_eq!((rows[0].last, rows[4].last), (Some(100), None));
        // With the viewer come the tables. What else it needs is there.
        assert_eq!((rows[4].comes, rows[1].comes), (4 * PIECE, 0));
        // So much is told before its app is opened, and nothing of an app that is here in part.
        assert_eq!(book.absent("org.viewer"), Some(4 * PIECE));
        assert_eq!(
            (book.absent("org.editor"), book.absent("org.own")),
            (None, None)
        );
        assert_eq!(book.progress(), (7 * PIECE + 100, 12 * PIECE + 100));
        assert_eq!(book.nobodys(), [1, 12]);
        let (first, nobodys) = book.rest();
        assert_eq!((first, nobodys), (2 * PIECE, PIECE + 100));
        let sizes: u64 = rows.iter().map(|row| row.size).sum();
        assert_eq!(first + nobodys + sizes, 7 * PIECE + 100);
    }

    #[test]
    fn x_fr38_a_trial_is_within_the_days_and_makes_them_no_longer() {
        // Used last on day 100: the editor once, the viewer on several.
        let days = |after: After| {
            let mut now = all_here();
            now.uses[VIEWER as usize] = (100, 2);
            let first = |feature: u32, find: &dyn Fn(&Book, Day) -> BTreeSet<u32>| {
                (100..200).find(|&day| find(&book(&now), day).contains(&feature))
            };
            [EDITOR, VIEWER].map(|one| {
                (
                    first(one, &|book, day| book.for_trial(day, after)).unwrap(),
                    first(one, &|book, day| book.expired(day, after)).unwrap(),
                )
            })
        };
        assert_eq!(days(After::default()), [(103, 107), (123, 130)]);
        // As the user chose them, however few.
        assert_eq!(days(After { once: 1, often: 2 }), [(100, 101), (101, 102)]);
        assert_eq!(days(After { once: 0, often: 90 }), [(100, 100), (183, 190)]);
    }

    #[test]
    fn x_fr38_a_use_ends_a_trial_and_what_is_to_do_has_its_day() {
        let after = After::default();
        let mut one = used(100, 2);
        one.on_trial(123);
        assert_eq!(Use::read(&one.bytes(), 1), [one]);
        // Whoever had it shown anew used it, also on the day the trial began.
        let mut same = used(123, 2);
        same.on_trial(123);
        assert!(same.on(123) && !same.on(123));
        assert_eq!(same, used(123, 2));
        assert!(one.on(125));
        assert_eq!(one, used(125, 2));

        let mut now = all_here();
        now.here = vec![0, 6, 10, 11];
        now.uses[VIEWER as usize] = (100, 2);
        let mut book = book(&now);
        assert_eq!(book.next_day(after), Some(123));
        book.uses[VIEWER as usize].on_trial(123);
        assert_eq!(book.next_day(after), Some(130));
        assert!(!book.was_on_trial(VIEWER, 123) && book.was_on_trial(VIEWER, 124));
        // The computer was off when it should have begun: it has a day all the same.
        book.uses[VIEWER as usize].on_trial(140);
        assert_eq!(book.next_day(after), Some(141));
    }

    #[test]
    fn x_fr38_a_use_counts_once_a_day() {
        let mut one = Use::default();
        assert!(one.on(100) && !one.on(100));
        assert_eq!(one, used(100, 1));
        assert!(one.on(101) && !one.on(99));
        assert_eq!(one, used(101, 2));
        let bytes = [Use::default().bytes(), one.bytes()].concat();
        assert_eq!(Use::read(&bytes, 3), [Use::default(), one, Use::default()]);
    }
}
