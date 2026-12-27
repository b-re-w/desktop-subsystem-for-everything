//! Where each file is on the volume. This is all that is kept of it: which record a file has, where its bytes begin, and
//! in which order the names of a folder are. Every other byte is worked out from it when it is read.
//!
//! All that is there is in one stretch from the beginning on, and behind it the volume is free.

use std::cmp::Ordering;
use std::collections::{BTreeMap, HashMap};

use crate::attribute::{self, len_here, Attribute, Head, RECORD, ROOM};
use crate::index::{Blocks, Entries, Root, BLOCK};
use crate::own;
use crate::tree::{Node, Times, Tree, Which, TOP};
use crate::{CLUSTER, SECTOR};

/// The number of the first of the rights. Those before have a meaning of their own.
pub const FIRST_RIGHT: u32 = 0x100;
/// How many names a file has at most.
const MOST_NAMES: usize = 1024;

/// What of the attributes of Windows a volume says: read-only, hidden, of the system, to be archived, temporary, and
/// not to be searched. The others are of how a file is kept, and here each is kept in the same way.
const KEPT_ATTRIBUTES: u32 = 0x2127;
const HIDDEN_OF_SYSTEM: u32 = 6;
/// What the names of a folder say beside, and those of a list of another kind.
const IS_FOLDER: u32 = 0x1000_0000;
const IS_LIST: u32 = 0x2000_0000;

/// How a volume is that does not come from its files.
#[derive(Debug, Clone)]
pub struct Form {
    /// How many sectors its partition has, and how many of the disk are before it.
    pub sectors: u64,
    pub before: u64,
    pub serial: u64,
    pub name: String,
    /// The large letter for each unit of a name, 65,536 of them: names are in the order of these.
    pub letters: Vec<u16>,
    /// The time that NTFS's own files say of themselves.
    pub made: u64,
}

/// A file as it is kept here.
struct Place {
    node: Node,
    /// The cluster where its bytes begin.
    at: u64,
    /// The first of its names, which are one behind the other, and how many it has.
    names: u32,
    count: u32,
    /// The list of what is in it, for a folder.
    list: u32,
}

const NONE: u32 = u32::MAX;

#[derive(Clone, Copy)]
struct Name {
    folder: u32,
    of: u32,
    text: u32,
    len: u16,
    /// Which rules it follows: those of Windows and of DOS both, or none.
    kind: u8,
}

/// What a list is of.
#[derive(Clone, Copy)]
enum Listed {
    /// Those of `sorted` from the first on.
    Names(u32, u32),
    RightsBySum,
    RightsById,
    Quotas,
    Nothing,
}

struct List {
    of: Listed,
    blocks: Blocks,
    /// Where its blocks are, and which of them are in use.
    at: u64,
    map_at: u64,
}

/// A further record of a file whose names have no room in its first.
#[derive(Clone, Copy)]
struct Further {
    of: u32,
    names: u32,
    count: u32,
}

/// What is in a stretch of clusters.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum What {
    Boot,
    Records,
    RecordsInUse,
    Mirror,
    Log,
    ClustersInUse,
    Letters,
    Definitions,
    Rights,
    Blocks(u32),
    BlocksInUse(u32),
    /// The list of the attributes of a file with many names.
    Attributes(u32),
    File(u32),
}

pub struct Table {
    form: Form,
    places: Vec<Place>,
    names: Vec<Name>,
    texts: String,
    /// The names of all folders, each folder's in their order.
    sorted: Vec<u32>,
    lists: Vec<List>,
    further: Vec<Further>,
    /// Where the list of attributes of a file is that has no room for it.
    attributes: BTreeMap<u32, u64>,
    rights: Vec<Vec<u8>>,
    places_of_rights: Vec<(u64, u32)>,
    rights_len: u64,
    /// The rights in the order of their sums.
    by_sum: Vec<u32>,
    stretches: Vec<(u64, What)>,
    /// How many clusters are in use, all from the first on, and how many there are.
    used: u64,
    clusters: u64,
    records: u32,
}

/// The number of a file here, for the one that the tree has for it.
fn index_of(which: Which) -> usize {
    match which {
        TOP => own::TOP,
        other => own::NAMES.len() + other as usize - 1,
    }
}

fn is_name(name: &str) -> bool {
    let len = name.encode_utf16().count();
    (1..=255).contains(&len)
        && !matches!(name, "." | "..")
        && !name.contains(['/', '\\', ':', '\0'])
}

/// Which clusters are in use, or which records, as the bits of a file, for the bytes from `at` on.
fn bits(at: u64, into: &mut [u8], is_set: impl Fn(u64) -> bool) {
    for (index, byte) in into.iter_mut().enumerate() {
        let first = (at + index as u64) * 8;
        *byte = (0..8).fold(0, |byte, bit| byte | u8::from(is_set(first + bit)) << bit);
    }
}

impl Table {
    /// The places for the files of `tree`. An error names what cannot be on a volume.
    pub fn new(tree: Tree, form: Form) -> Result<Table, String> {
        if form.letters.len() != 1 << 16 {
            return Err("there is not a large letter for each".to_owned());
        }
        if !tree.nodes.first().is_some_and(|top| top.is_folder) {
            return Err("the first one is not the top folder".to_owned());
        }
        if u32::try_from(tree.nodes.len() + tree.names.len()).is_err() {
            return Err("there are too many files".to_owned());
        }
        let clusters = form.sectors.saturating_sub(1) * SECTOR / CLUSTER;
        let mut table = Table {
            form,
            places: Vec::with_capacity(tree.nodes.len() + own::NAMES.len()),
            names: Vec::with_capacity(tree.names.len() + own::NAMES.len()),
            texts: String::new(),
            sorted: Vec::new(),
            lists: Vec::new(),
            further: Vec::new(),
            attributes: BTreeMap::new(),
            rights: vec![own::rights()],
            places_of_rights: Vec::new(),
            rights_len: 0,
            by_sum: Vec::new(),
            stretches: Vec::new(),
            used: 0,
            clusters,
            records: 0,
        };
        table.take_files(tree)?;
        table.sort_names()?;
        table.divide_names();
        table.sort_rights();
        table.make_lists();
        table.lay_out()?;
        Ok(table)
    }

    /// How much memory it takes.
    pub fn len(&self) -> usize {
        fn of<T>(all: &Vec<T>) -> usize {
            all.capacity() * size_of::<T>()
        }
        of(&self.places)
            + of(&self.names)
            + self.texts.capacity()
            + of(&self.sorted)
            + of(&self.lists)
            + (self.lists.iter().map(|one| one.blocks.len())).sum::<usize>()
            + of(&self.further)
            + of(&self.stretches)
            + self.rights.iter().map(Vec::len).sum::<usize>()
    }

    pub fn is_empty(&self) -> bool {
        false
    }

    /// How many bytes of the volume are in use, though they take no room anywhere.
    pub fn used(&self) -> u64 {
        self.used * CLUSTER
    }

    /// How many records there are for files.
    pub fn records(&self) -> u32 {
        self.records
    }

    pub(crate) fn form(&self) -> &Form {
        &self.form
    }

    /// The number that the tree has for the file `index`, and how long it is.
    pub(crate) fn file(&self, index: u32) -> (Which, u64) {
        let which = index - own::NAMES.len() as u32 + 1;
        (which, self.places[index as usize].node.len)
    }

    /// Where the file is, below the top folder, by the first of its names. Folders have a `\\` between them.
    pub fn path(&self, which: Which) -> String {
        let (mut names, mut at) = (Vec::new(), index_of(which));
        while at != own::TOP {
            let name = self.places[at].names;
            names.push(self.text(name));
            at = self.names[name as usize].folder as usize;
        }
        names.reverse();
        names.join("\\")
    }

    /// How long the file is.
    pub fn len_of(&self, which: Which) -> u64 {
        self.places[index_of(which)].node.len
    }

    fn take_files(&mut self, tree: Tree) -> Result<(), String> {
        // The same rights are there once.
        let mut known: HashMap<&[u8], u32> = HashMap::new();
        let first = own::rights();
        known.insert(&first, 0);
        let mut numbers = Vec::with_capacity(tree.rights.len());
        for one in &tree.rights {
            if one.len() > 64 << 10 {
                return Err("the rights of a file are too long".to_owned());
            }
            let next = known.len() as u32;
            let number = *known.entry(one).or_insert(next);
            if number == next {
                self.rights.push(one.clone());
            }
            numbers.push(number);
        }
        let mut made = tree.nodes.into_iter().map(|mut node| {
            let number = numbers.get(node.rights as usize);
            node.rights = *number.ok_or("a file has rights that nobody told of")?;
            node.attributes &= KEPT_ATTRIBUTES;
            if node.is_folder && node.len != 0 {
                return Err("a folder holds bytes".to_owned());
            }
            Ok(Place {
                node,
                at: 0,
                names: 0,
                count: 0,
                list: NONE,
            })
        });
        let mut top = made.next().transpose()?;
        let when = self.form.made;
        // Of every disk the top folder is hidden and of the system, whatever the folder is that it is made of.
        if let Some(top) = &mut top {
            top.node.attributes |= HIDDEN_OF_SYSTEM;
        }
        let times = Times {
            made: when,
            written: when,
            changed: when,
            read: when,
        };
        for index in 0..own::NAMES.len() {
            let own = Place {
                node: Node {
                    is_folder: index == own::MORE,
                    len: 0,
                    attributes: HIDDEN_OF_SYSTEM,
                    times,
                    rights: 0,
                },
                at: 0,
                names: 0,
                count: 0,
                list: NONE,
            };
            let place = match index {
                own::TOP => top.take().unwrap_or(own),
                _ => own,
            };
            self.places.push(place);
        }
        for one in made {
            self.places.push(one?);
        }

        let mut told: Vec<Name> = Vec::with_capacity(self.names.capacity());
        for (index, name) in own::NAMES.iter().enumerate() {
            let in_more = own::IN_MORE.contains(&index);
            let folder = if in_more { own::MORE } else { own::TOP };
            told.push(self.name(folder, index, name, 3)?);
        }
        for one in &tree.names {
            let (folder, of) = (index_of(one.folder), index_of(one.of));
            let name = &one.name;
            if !is_name(name) {
                return Err(format!("{name:?} is no name of a file"));
            }
            if one.of == TOP || !self.places.get(folder).is_some_and(|it| it.node.is_folder) {
                return Err(format!("{name} is in no folder"));
            }
            if of >= self.places.len() {
                return Err(format!("{name} is the name of nothing"));
            }
            told.push(self.name(folder, of, name, 0)?);
        }
        // The names of each file one behind the other.
        told.sort_by_key(|one| one.of);
        self.names = told;
        for (index, name) in self.names.iter().enumerate() {
            let place = &mut self.places[name.of as usize];
            if place.count == 0 {
                place.names = index as u32;
            }
            place.count += 1;
        }
        for place in &self.places {
            if place.count == 0 {
                return Err("a file has no name".to_owned());
            }
            if place.node.is_folder && place.count > 1 || place.count as usize > MOST_NAMES {
                let name = self.text(place.names);
                return Err(format!("{name} has too many names"));
            }
        }
        self.all_are_below_the_top()
    }

    fn name(&mut self, folder: usize, of: usize, name: &str, kind: u8) -> Result<Name, String> {
        let text = u32::try_from(self.texts.len()).map_err(|_| "the names are too long")?;
        self.texts.push_str(name);
        Ok(Name {
            folder: folder as u32,
            of: of as u32,
            text,
            len: name.len() as u16,
            kind,
        })
    }

    /// Folders that are in each other are in no other, and nobody could find them.
    fn all_are_below_the_top(&self) -> Result<(), String> {
        let mut is_below = vec![false; self.places.len()];
        is_below[own::TOP] = true;
        let mut way = Vec::new();
        for (index, place) in self.places.iter().enumerate() {
            if !place.node.is_folder {
                continue;
            }
            let mut at = index;
            while !is_below[at] {
                if way.len() > self.places.len() {
                    return Err("a folder is in itself".to_owned());
                }
                way.push(at);
                at = self.names[self.places[at].names as usize].folder as usize;
            }
            way.drain(..).for_each(|one| is_below[one] = true);
        }
        Ok(())
    }

    fn text(&self, name: u32) -> &str {
        let name = self.names[name as usize];
        &self.texts[name.text as usize..name.text as usize + usize::from(name.len)]
    }

    /// The order of names in a folder: by their large letters, and those that are the same in these by themselves.
    fn order(&self, one: u32, other: u32) -> Ordering {
        let large = |name: u32| {
            let units = self.text(name).encode_utf16();
            units.map(|unit| self.form.letters[usize::from(unit)])
        };
        let units = |name: u32| self.text(name).encode_utf16();
        large(one)
            .cmp(large(other))
            .then_with(|| units(one).cmp(units(other)))
    }

    fn sort_names(&mut self) -> Result<(), String> {
        let mut sorted: Vec<u32> = (0..self.names.len() as u32).collect();
        sorted.sort_unstable_by(|one, other| {
            let folder = |name: u32| self.names[name as usize].folder;
            folder(*one)
                .cmp(&folder(*other))
                .then_with(|| self.order(*one, *other))
        });
        let same = sorted.windows(2).find(|two| {
            let [one, other] = [two[0], two[1]].map(|name| self.names[name as usize].folder);
            one == other && self.text(two[0]) == self.text(two[1])
        });
        if let Some(two) = same {
            return Err(format!("a folder has {} twice", self.text(two[0])));
        }
        self.sorted = sorted;
        Ok(())
    }

    fn name_len(&self, name: u32) -> usize {
        66 + self.text(name).encode_utf16().count() * 2
    }

    /// Gives each file whose names have no room in its first record more of them.
    fn divide_names(&mut self) {
        /// What a file has beside its names: its times, and its bytes elsewhere.
        const BESIDE: usize = 96 + 88;
        let mut further = Vec::new();
        for (of, place) in self.places.iter().enumerate() {
            let names = place.names..place.names + place.count;
            let len = |name: u32| len_here("", self.name_len(name));
            if place.count == 1 || names.clone().map(len).sum::<usize>() + BESIDE <= ROOM {
                continue;
            }
            let (mut first, mut used) = (names.start, 0);
            for name in names.clone() {
                if used + len(name) > ROOM {
                    further.push((of, first, name - first));
                    (first, used) = (name, 0);
                }
                used += len(name);
            }
            further.push((of, first, names.end - first));
        }
        let further = further.into_iter().map(|(of, names, count)| Further {
            of: of as u32,
            names,
            count,
        });
        self.further = further.collect();
    }

    fn sort_rights(&mut self) {
        let mut by_sum: Vec<u32> = (0..self.rights.len() as u32).collect();
        by_sum.sort_by_key(|one| (own::sum_of_rights(&self.rights[*one as usize]), *one));
        self.by_sum = by_sum;
        (self.places_of_rights, self.rights_len) = own::places_of_rights(&self.rights);
    }

    fn make_lists(&mut self) {
        /// What a record has left for the entries of a list whose name is `name`, with `beside` in it.
        fn left(beside: usize, name: &str) -> usize {
            ROOM - beside - len_here(name, 32)
        }
        let mut next = 0;
        for index in 0..self.places.len() {
            if !self.places[index].node.is_folder {
                continue;
            }
            let first = next
                + (self.sorted[next..])
                    .partition_point(|name| (self.names[*name as usize].folder as usize) < index);
            let count = (self.sorted[first..])
                .partition_point(|name| self.names[*name as usize].folder as usize == index);
            next = first + count;
            let beside = 96 + len_here("", self.name_len(self.places[index].names));
            self.places[index].list = self.lists.len() as u32;
            let of = Listed::Names(first as u32, count as u32);
            self.list(of, left(beside, "$I30"));
        }
        // Two lists share the record of the rights.
        self.list(Listed::RightsBySum, 256);
        self.list(Listed::RightsById, 256);
        self.list(Listed::Nothing, 256);
        self.list(Listed::Quotas, 256);
    }

    fn list(&mut self, of: Listed, room: usize) {
        let blocks = Blocks::of(&In(self, of), room);
        self.lists.push(List {
            of,
            blocks,
            at: 0,
            map_at: 0,
        });
    }

    /// The list `back` from the end: those that are not of a folder are the last.
    fn of_ntfs(&self, back: usize) -> u32 {
        (self.lists.len() - back) as u32
    }

    fn lay_out(&mut self) -> Result<(), String> {
        let files = (self.places.len() - own::NAMES.len() + self.further.len()) as u64;
        // As many as there are in whole bytes of the bits that say which are in use.
        let records = (u64::from(own::FIRST) + files).next_multiple_of(64);
        self.records = u32::try_from(records).map_err(|_| "there are too many files")?;
        let mut next = 0;
        let mut stretches = Vec::with_capacity(self.places.len());
        let mut take = |len: u64, what: What| {
            let at = next;
            if len > 0 {
                stretches.push((at, what));
                next += len.div_ceil(CLUSTER);
            }
            at
        };
        let lens = [
            (own::BOOT, own::BOOT_LEN, What::Boot),
            (own::RECORDS, records * RECORD as u64, What::Records),
            (
                own::MIRROR,
                u64::from(own::MIRRORED) * RECORD as u64,
                What::Mirror,
            ),
            (own::LOG, own::LOG_LEN, What::Log),
            (
                own::CLUSTERS,
                self.clusters.div_ceil(64) * 8,
                What::ClustersInUse,
            ),
            (own::LETTERS, 2 << 16, What::Letters),
            (own::DEFINITIONS, own::DEFINITIONS_LEN, What::Definitions),
        ];
        for (index, len, what) in lens {
            self.places[index].node.len = len;
            self.places[index].at = take(len, what);
        }
        // This is what the bits of the records and the rights are for, and neither has a name that says bytes.
        self.places[own::VOLUME].at = take(records / 8, What::RecordsInUse);
        self.places[own::RIGHTS].at = take(self.rights_len, What::Rights);
        for (number, list) in (0..).zip(&mut self.lists) {
            let count = list.blocks.count() as u64;
            list.at = take(count * BLOCK as u64, What::Blocks(number));
            list.map_at = take(count.div_ceil(64) * 8, What::BlocksInUse(number));
        }
        let mut attributes = BTreeMap::new();
        for one in &self.further {
            let len = self.places[one.of as usize].count as usize + 2;
            if len * ENTRY > ROOM_OF_LIST && !attributes.contains_key(&one.of) {
                let at = take((len * ENTRY) as u64, What::Attributes(one.of));
                attributes.insert(one.of, at);
            }
        }
        self.attributes = attributes;
        for (index, place) in self.places.iter_mut().enumerate().skip(own::NAMES.len()) {
            place.at = take(place.node.len, What::File(index as u32));
        }
        if next > self.clusters {
            return Err(format!(
                "the files are {} bytes, and the volume has {}",
                next * CLUSTER,
                self.clusters * CLUSTER
            ));
        }
        self.used = next;
        self.stretches = stretches;
        Ok(())
    }

    /// What is in the cluster `cluster`, from which one on, and which one is behind it.
    pub(crate) fn stretch(&self, cluster: u64) -> (Option<What>, u64, u64) {
        if cluster >= self.used {
            return (None, self.used, u64::MAX);
        }
        let behind = self.stretches.partition_point(|(at, _)| *at <= cluster);
        let (at, what) = self.stretches[behind - 1];
        let end = self.stretches.get(behind).map_or(self.used, |(at, _)| *at);
        (Some(what), at, end)
    }

    /// The record of the file `index`.
    fn record_of(index: u32) -> u32 {
        let own = own::NAMES.len() as u32;
        match index as usize {
            of_more if own::IN_MORE.contains(&of_more) => {
                own::RECORDS_OF_MORE + index - own::IN_MORE.start as u32
            }
            other if other < own as usize => index,
            _ => own::FIRST + index - own,
        }
    }

    fn sequence(record: u32) -> u16 {
        match record {
            1..16 => record as u16,
            _ => 1,
        }
    }

    /// What names a record from elsewhere.
    fn reference(record: u32) -> u64 {
        u64::from(record) | u64::from(Self::sequence(record)) << 48
    }

    fn first_further(&self) -> u32 {
        own::FIRST + (self.places.len() - own::NAMES.len()) as u32
    }

    /// The further records of the file `index`, the first and how many.
    fn further_of(&self, index: u32) -> std::ops::Range<usize> {
        let first = self.further.partition_point(|one| one.of < index);
        let count = self.further[first..].partition_point(|one| one.of == index);
        first..first + count
    }

    /// The bits of the records that are in use, from the byte `at` on.
    pub(crate) fn records_in_use(&self, at: u64, into: &mut [u8]) {
        let end = u64::from(self.first_further()) + self.further.len() as u64;
        bits(at, into, |record| {
            let own = u64::from(own::RECORDS_OF_MORE);
            record < u64::from(own::KEPT.end)
                || (own..own + own::IN_MORE.len() as u64).contains(&record)
                || (u64::from(own::FIRST)..end).contains(&record)
        });
    }

    /// The bits of the clusters that are in use. There are none behind the last, which are as if in use.
    pub(crate) fn clusters_in_use(&self, at: u64, into: &mut [u8]) {
        bits(at, into, |cluster| {
            cluster < self.used || cluster >= self.clusters
        });
    }

    pub(crate) fn blocks_in_use(&self, list: u32, at: u64, into: &mut [u8]) {
        let count = self.lists[list as usize].blocks.count() as u64;
        bits(at, into, |block| block < count);
    }

    pub(crate) fn block(&self, list: u32, number: u64) -> Vec<u8> {
        let list = &self.lists[list as usize];
        list.blocks.block(&In(self, list.of), number as usize)
    }

    pub(crate) fn boot(&self) -> Vec<u8> {
        let at = |index: usize| self.places[index].at;
        own::boot(
            self.form.sectors - 1,
            self.form.before,
            at(own::RECORDS),
            at(own::MIRROR),
            self.form.serial,
        )
    }

    pub(crate) fn read_rights(&self, at: u64, into: &mut [u8]) {
        own::read_rights(&self.rights, &self.places_of_rights, at, into);
    }

    /// The record `number`.
    pub(crate) fn record(&self, number: u32) -> [u8; RECORD] {
        const IN_USE: u16 = 1;
        let own = own::NAMES.len() as u32;
        let more = own::RECORDS_OF_MORE..own::RECORDS_OF_MORE + own::IN_MORE.len() as u32;
        let first_further = self.first_further();
        let mut head = Head {
            number,
            sequence: Self::sequence(number),
            names: 0,
            flags: IN_USE,
            base: 0,
        };
        let index = match number {
            _ if number < own::KEPT.start => number,
            _ if more.contains(&number) => number - more.start + own::IN_MORE.start as u32,
            _ if own::KEPT.contains(&number) => {
                let place = &self.places[own::RECORDS];
                let nothing = Attribute::here(attribute::DATA, "", &[]);
                return attribute::record(&head, &[Self::times(&place.node), nothing]);
            }
            _ if (own::FIRST..first_further).contains(&number) => number - own::FIRST + own,
            _ => {
                let further = number.checked_sub(first_further);
                let further = further.and_then(|at| self.further.get(at as usize));
                let Some(further) = further else {
                    head.flags = 0;
                    return attribute::record(&head, &[]);
                };
                head.base = Self::reference(Self::record_of(further.of));
                let names = further.names..further.names + further.count;
                let names: Vec<_> = names.map(|name| self.name_attribute(name)).collect();
                return attribute::record(&head, &names);
            }
        };
        let place = &self.places[index as usize];
        head.names = place.count as u16;
        head.flags |= match index as usize {
            own::RIGHTS => 8,
            one if own::IN_MORE.contains(&one) => 4 | 8,
            _ => u16::from(place.node.is_folder) << 1,
        };
        let mut attributes = vec![Self::times(&place.node)];
        if self.further_of(index).is_empty() {
            let names = place.names..place.names + place.count;
            attributes.extend(names.map(|name| self.name_attribute(name)));
        } else {
            attributes.push(match self.attributes.get(&index) {
                Some(at) => {
                    let len = (place.count as u64 + 2) * ENTRY as u64;
                    Attribute::elsewhere(attribute::LIST, "", Some(*at), len)
                }
                None => Attribute::here(attribute::LIST, "", &self.attributes_of(index)),
            });
        }
        self.add_what_it_holds(index as usize, &mut attributes);
        attribute::record(&head, &attributes)
    }

    fn times(node: &Node) -> Attribute {
        let mut value = Vec::with_capacity(72);
        for time in [
            node.times.made,
            node.times.written,
            node.times.changed,
            node.times.read,
        ] {
            value.extend(time.to_le_bytes());
        }
        value.extend(node.attributes.to_le_bytes());
        // Its versions, its kind and its owner, of which nothing is said.
        value.extend([0; 16]);
        value.extend((FIRST_RIGHT + node.rights).to_le_bytes());
        // What of a quota it takes, and its place in a journal: there is neither.
        value.extend([0; 16]);
        Attribute::here(attribute::TIMES, "", &value)
    }

    fn name_attribute(&self, name: u32) -> Attribute {
        Attribute::here(attribute::NAME, "", &self.name_value(name))
    }

    /// What a name says, in the record of its file and in the list of its folder alike.
    fn name_value(&self, name: u32) -> Vec<u8> {
        let one = self.names[name as usize];
        let node = &self.places[one.of as usize].node;
        let mut value = Vec::with_capacity(self.name_len(name));
        let folder = Self::reference(Self::record_of(one.folder));
        value.extend(folder.to_le_bytes());
        let times = node.times;
        let room = node.len.next_multiple_of(CLUSTER);
        for word in [
            times.made,
            times.written,
            times.changed,
            times.read,
            room,
            node.len,
        ] {
            value.extend(word.to_le_bytes());
        }
        let is_list = one.of as usize == own::RIGHTS || own::IN_MORE.contains(&(one.of as usize));
        let beside = match (node.is_folder, is_list) {
            (true, _) => IS_FOLDER,
            (_, true) => IS_LIST,
            _ => 0,
        };
        value.extend((node.attributes | beside).to_le_bytes());
        value.extend([0; 4]);
        let text = self.text(name);
        value.push(text.encode_utf16().count() as u8);
        value.push(one.kind);
        value.extend(crate::units(text));
        value
    }

    /// The list of the attributes of a file that has further records.
    pub(crate) fn attributes_of(&self, index: u32) -> Vec<u8> {
        let mut list = Vec::new();
        let mut put = |kind: u32, record: u32, number: u16| {
            let from = list.len();
            list.extend(kind.to_le_bytes());
            list.extend((ENTRY as u16).to_le_bytes());
            // It has no name, whose place would be right behind this.
            list.extend([0, 0x1A]);
            list.extend([0; 8]);
            list.extend(Self::reference(record).to_le_bytes());
            list.extend(number.to_le_bytes());
            list.resize(from + ENTRY, 0);
        };
        let own = Self::record_of(index);
        put(attribute::TIMES, own, 0);
        for further in self.further_of(index) {
            let record = self.first_further() + further as u32;
            for number in 0..self.further[further].count {
                put(attribute::NAME, record, number as u16);
            }
        }
        // Behind the times and this list.
        put(attribute::DATA, own, 2);
        list
    }

    fn add_what_it_holds(&self, index: usize, into: &mut Vec<Attribute>) {
        let place = &self.places[index];
        match index {
            own::VOLUME => {
                let name: Vec<u8> = crate::units(&self.form.name).collect();
                into.push(Attribute::here(attribute::VOLUME_NAME, "", &name));
                // Its version is 3.1, and it has nothing to be looked after.
                let told = [0, 0, 0, 0, 0, 0, 0, 0, 3, 1, 0, 0];
                into.push(Attribute::here(attribute::VOLUME, "", &told));
                into.push(Attribute::here(attribute::DATA, "", &[]));
            }
            own::RIGHTS => {
                let at = Some(place.at);
                into.push(Attribute::elsewhere(
                    attribute::DATA,
                    "$SDS",
                    at,
                    self.rights_len,
                ));
                self.add_lists(
                    &[
                        ("$SDH", 0x12, self.of_ntfs(4)),
                        ("$SII", 0x10, self.of_ntfs(3)),
                    ],
                    into,
                );
            }
            own::QUOTAS => {
                self.add_lists(
                    &[("$O", 0x11, self.of_ntfs(2)), ("$Q", 0x10, self.of_ntfs(1))],
                    into,
                );
            }
            own::IDS => self.add_lists(&[("$O", 0x13, self.of_ntfs(2))], into),
            own::LINKS => self.add_lists(&[("$R", 0x13, self.of_ntfs(2))], into),
            _ if place.node.is_folder => self.add_lists(&[("$I30", 1, place.list)], into),
            _ => {
                into.push(match place.node.len {
                    0 => Attribute::here(attribute::DATA, "", &[]),
                    len => Attribute::elsewhere(attribute::DATA, "", Some(place.at), len),
                });
                if index == own::BROKEN {
                    // A file as long as the volume, with the clusters that cannot be used in it: none.
                    let len = self.clusters * CLUSTER;
                    into.push(Attribute::elsewhere(attribute::DATA, "$Bad", None, len));
                }
                if index == own::RECORDS {
                    let at = Some(self.places[own::VOLUME].at);
                    let len = u64::from(self.records) / 8;
                    into.push(Attribute::elsewhere(attribute::BITMAP, "", at, len));
                }
            }
        }
    }

    /// Adds lists by their names, their orders and their numbers here. Attributes are in the order of their kinds.
    fn add_lists(&self, lists: &[(&str, u32, u32)], into: &mut Vec<Attribute>) {
        let all = || {
            lists.iter().map(|(name, order, number)| {
                let list = &self.lists[*number as usize];
                (*name, *order, list, list.blocks.count() as u64)
            })
        };
        for (name, order, list, _) in all() {
            let of = match list.of {
                Listed::Names(..) => attribute::NAME,
                _ => 0,
            };
            let value = list.blocks.root(&In(self, list.of), &Root { of, order });
            into.push(Attribute::here(attribute::ROOT, name, &value));
        }
        for (name, _, list, count) in all().filter(|(.., count)| *count > 0) {
            let len = count * BLOCK as u64;
            into.push(Attribute::elsewhere(
                attribute::BLOCKS,
                name,
                Some(list.at),
                len,
            ));
        }
        for (name, _, list, count) in all().filter(|(.., count)| *count > 0) {
            let len = count.div_ceil(64) * 8;
            into.push(Attribute::elsewhere(
                attribute::BITMAP,
                name,
                Some(list.map_at),
                len,
            ));
        }
    }
}

/// How long an entry of the list of attributes is, and how much of such a list has room in a record.
const ENTRY: usize = 32;
const ROOM_OF_LIST: usize = ROOM - 96 - 88 - 24;

/// The entries of a list of `Table`.
struct In<'a>(&'a Table, Listed);

/// The numbers of the rights and the default of the quotas, as far as their lists have them behind the key.
const OF_RIGHTS: usize = 20;
const OF_QUOTA: usize = 48;

fn entry(into: &mut Vec<u8>, key: &[u8], value: &[u8]) {
    let head = [16 + key.len(), value.len(), 0, 0, 0, key.len(), 0, 0];
    into.extend(
        head.into_iter()
            .flat_map(|half| (half as u16).to_le_bytes()),
    );
    into.extend(key);
    into.extend(value);
}

impl Entries for In<'_> {
    fn count(&self) -> usize {
        match self.1 {
            Listed::Names(_, count) => count as usize,
            Listed::RightsBySum | Listed::RightsById => self.0.rights.len(),
            Listed::Quotas => 1,
            Listed::Nothing => 0,
        }
    }

    fn len(&self, index: usize) -> usize {
        attribute::rounded(match self.1 {
            Listed::Names(first, _) => 16 + self.0.name_len(self.0.sorted[first as usize + index]),
            Listed::RightsBySum => 16 + 8 + OF_RIGHTS + 4,
            Listed::RightsById => 16 + 4 + OF_RIGHTS,
            Listed::Quotas => 16 + 4 + OF_QUOTA,
            Listed::Nothing => 0,
        })
    }

    fn put(&self, index: usize, into: &mut Vec<u8>) {
        let table = self.0;
        let of_right = |number: u32| {
            let right = &table.rights[number as usize];
            let place = table.places_of_rights[number as usize];
            let id = FIRST_RIGHT + number;
            (id, own::head_of_rights(right, id, place))
        };
        match self.1 {
            Listed::Names(first, _) => {
                let name = table.sorted[first as usize + index];
                let of = Table::record_of(table.names[name as usize].of);
                let value = table.name_value(name);
                into.extend(Table::reference(of).to_le_bytes());
                into.extend([0; 2]);
                into.extend((value.len() as u16).to_le_bytes());
                into.extend([0; 4]);
                into.extend(value);
            }
            Listed::RightsBySum => {
                let (_, value) = of_right(table.by_sum[index]);
                // The sum and the number, which are the first two words of what is told.
                entry(into, &value[..8], &value);
                into.extend(crate::units("II"));
            }
            Listed::RightsById => {
                let (id, value) = of_right(index as u32);
                entry(into, &id.to_le_bytes(), &value);
            }
            Listed::Quotas => {
                // What holds for everybody that nothing is said of: no limit.
                const DEFAULT: u32 = 1;
                let mut value = Vec::with_capacity(OF_QUOTA);
                value.extend([2u32, 1].into_iter().flat_map(u32::to_le_bytes));
                for word in [0, table.form.made, u64::MAX, u64::MAX, 0] {
                    value.extend(word.to_le_bytes());
                }
                entry(into, &DEFAULT.to_le_bytes(), &value);
            }
            Listed::Nothing => {}
        }
    }
}
