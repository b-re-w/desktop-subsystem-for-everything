//! Gives each file its place on the volume, and makes the file that a [`Table`] is read from.
//!
//! A file that was on the volume before has the place it had, as long as it is the same: a guest that wrote to the
//! volume did so by its places.

use std::cmp::Ordering;
use std::collections::{BTreeMap, HashMap, HashSet};

use crate::attribute::{self, len_here, RECORD, ROOM};
use crate::index::{blocks_for, Block, BLOCK};
use crate::own;
use crate::rows::{Row, Writer};
use crate::table::{
    len_of_extended, len_of_list, name_len, room_of_list, Form, Further, List, Listed, Name, Place,
    Stretch, Table, What, FREE, FURTHER, LISTS, MARK, NONE,
};
use crate::tree::{Extended, Node, Times, Tree, MOST_OF_EXTENDED, TOP};
use crate::{CLUSTER, SECTOR};

/// How many names a file has at most.
const MOST_NAMES: usize = 1024;

/// What of the attributes of Windows a volume says: read-only, hidden, of the system, to be archived, temporary, and
/// not to be searched. The others are of how a file is kept, and here each is kept in the same way.
const KEPT_ATTRIBUTES: u32 = 0x2127;

fn is_name(name: &str) -> bool {
    let len = name.encode_utf16().count();
    (1..=255).contains(&len)
        && !matches!(name, "." | "..")
        && !name.contains(['/', '\\', ':', '\0'])
}

fn clusters_of(len: u64) -> u64 {
    len.div_ceil(CLUSTER)
}

struct Plan<'a> {
    form: Form,
    clusters: u64,
    places: Vec<Place>,
    names: Vec<Name>,
    texts: String,
    sorted: Vec<u32>,
    lists: Vec<List>,
    blocks: Vec<Block>,
    further: Vec<Further>,
    rights: Vec<Vec<u8>>,
    by_sum: Vec<u32>,
    places_of_rights: Vec<(u64, u32)>,
    rights_len: u64,
    extended: Vec<Extended>,
    attributes: BTreeMap<u32, u64>,
    stretches: Vec<Stretch>,
    /// How many records there is room for.
    records: u32,
    /// The table of before, and the number that each file had there.
    before: Option<&'a Table>,
    had: Vec<u32>,
}

/// The file with the places for the files of `tree`. An error names what cannot be on a volume.
pub fn plan(tree: Tree, form: Form, before: Option<&Table>) -> Result<Vec<u8>, String> {
    if form.letters.len() != 1 << 16 {
        return Err("there is not a large letter for each".to_owned());
    }
    if !tree.nodes.first().is_some_and(|top| top.is_folder) {
        return Err("the first one is not the top folder".to_owned());
    }
    if u32::try_from(tree.nodes.len() + tree.names.len()).is_err() {
        return Err("there are too many files".to_owned());
    }
    // Another volume, on which no place means anything.
    let before = before.filter(|it| it.sectors() == form.sectors);
    let mut plan = Plan {
        clusters: form.sectors.saturating_sub(1) * SECTOR / CLUSTER,
        form,
        places: Vec::with_capacity(tree.nodes.len() + own::NAMES.len()),
        names: Vec::new(),
        texts: String::new(),
        sorted: Vec::new(),
        lists: Vec::new(),
        blocks: Vec::new(),
        further: Vec::new(),
        rights: vec![own::rights()],
        by_sum: Vec::new(),
        places_of_rights: Vec::new(),
        rights_len: 0,
        extended: Vec::new(),
        attributes: BTreeMap::new(),
        stretches: Vec::new(),
        records: 0,
        before,
        had: Vec::new(),
    };
    plan.take_files(tree)?;
    plan.sort_names()?;
    plan.divide_names();
    plan.sort_rights();
    plan.make_lists();
    plan.find_what_was();
    plan.give_records()?;
    plan.lay_out()?;
    Ok(plan.file())
}

impl Plan<'_> {
    fn take_files(&mut self, tree: Tree) -> Result<(), String> {
        let is_long = |one: &Extended| one.name.len() + one.value.len() > MOST_OF_EXTENDED;
        if tree.extended.iter().any(is_long) {
            return Err("an extended attribute of a file is too long".to_owned());
        }
        self.extended = tree.extended;
        // The same rights are there once.
        let mut known: HashMap<&[u8], u32> = HashMap::new();
        let first = own::rights();
        known.insert(&first, 0);
        let mut numbers = Vec::with_capacity(tree.rights.len());
        // Those of before keep their numbers, which are in the records of the files.
        let of_before = self.before.map(|it| it.all_rights()).unwrap_or_default();
        for one in of_before.iter().chain(&tree.rights) {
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
        let numbers = &numbers[of_before.len()..];
        let place = |node: Node, rights: u32| Place {
            attributes: node.attributes,
            rights,
            len: node.len,
            times: node.times,
            id: node.id,
            at: 0,
            record: NONE,
            names: 0,
            count: 0,
            sequence: 1,
            // Which one is found out later.
            list: if node.is_folder { 0 } else { NONE },
            extended: node.extended.unwrap_or(NONE),
        };
        let count_of_extended = self.extended.len();
        let mut made = tree.nodes.into_iter().map(|node| {
            let rights = numbers.get(node.rights as usize);
            let rights = *rights.ok_or("a file has rights that nobody told of")?;
            if node.is_folder && (node.len != 0 || node.extended.is_some()) {
                return Err("a folder holds bytes".to_owned());
            }
            if (node.extended).is_some_and(|one| one as usize >= count_of_extended) {
                return Err("a file has an attribute that nobody told of".to_owned());
            }
            let attributes = node.attributes & KEPT_ATTRIBUTES;
            Ok(place(Node { attributes, ..node }, rights))
        });
        let mut top = made.next().transpose()?;
        // Of every disk the top folder is hidden and of the system, whatever the folder is that it is made of.
        if let Some(top) = &mut top {
            top.attributes = own::HIDDEN_OF_SYSTEM;
        }
        let when = self.form.made;
        for index in 0..own::NAMES.len() {
            let own = Node {
                is_folder: index == own::MORE,
                attributes: own::attributes(index),
                times: Times {
                    made: when,
                    written: when,
                    changed: when,
                    read: when,
                },
                ..Node::default()
            };
            self.places.push(match index {
                own::TOP => top.take().unwrap_or_else(|| place(own, 0)),
                _ => place(own, 0),
            });
        }
        for one in made {
            self.places.push(one?);
        }

        let mut told: Vec<Name> = Vec::with_capacity(tree.names.len() + own::NAMES.len());
        for (index, name) in own::NAMES.iter().enumerate() {
            let in_more = own::IN_MORE.contains(&index);
            let folder = if in_more { own::MORE } else { own::TOP };
            // Windows gives those of the last folder names of no kind.
            let kind = if in_more { 0 } else { 3 };
            told.push(self.name(folder, index, name, kind)?);
        }
        for one in &tree.names {
            let [folder, of] = [one.folder, one.of].map(Table::index_of);
            let name = &one.name;
            if !is_name(name) {
                return Err(format!("{name:?} is no name of a file"));
            }
            if one.of == TOP || !self.places.get(folder).is_some_and(Place::is_folder) {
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
            place.count = place.count.saturating_add(1);
        }
        for place in &self.places {
            if place.count == 0 {
                return Err("a file has no name".to_owned());
            }
            if place.is_folder() && place.count > 1 || usize::from(place.count) > MOST_NAMES {
                let name = self.text(place.names);
                return Err(format!("{name} has too many names"));
            }
        }
        self.all_are_below_the_top()
    }

    fn name(&mut self, folder: usize, of: usize, name: &str, kind: u16) -> Result<Name, String> {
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
            if !place.is_folder() {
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
        let name = &self.names[name as usize];
        &self.texts[name.text as usize..name.text as usize + usize::from(name.len)]
    }

    /// The order of names in a folder: by their large letters, and those that are the same in these by themselves.
    fn order(&self, one: u32, other: u32) -> Ordering {
        let [one, other] = [one, other].map(|name| self.text(name));
        let large = |text: &str| -> Vec<u16> {
            let units = text.encode_utf16();
            units
                .map(|unit| self.form.letters[usize::from(unit)])
                .collect()
        };
        large(one)
            .cmp(&large(other))
            .then_with(|| one.encode_utf16().cmp(other.encode_utf16()))
    }

    fn sort_names(&mut self) -> Result<(), String> {
        let mut sorted: Vec<u32> = (0..self.names.len() as u32).collect();
        let folder = |name: u32| self.names[name as usize].folder;
        sorted.sort_unstable_by(|one, other| {
            folder(*one)
                .cmp(&folder(*other))
                .then_with(|| self.order(*one, *other))
        });
        let same = sorted
            .windows(2)
            .find(|two| folder(two[0]) == folder(two[1]) && self.text(two[0]) == self.text(two[1]));
        if let Some(two) = same {
            return Err(format!("a folder has {} twice", self.text(two[0])));
        }
        self.sorted = sorted;
        Ok(())
    }

    /// How long what the record of a file says of its extended attribute is.
    fn len_of_extended(&self, place: &Place) -> usize {
        let one = self.extended.get(place.extended as usize);
        one.map_or(0, len_of_extended)
    }

    /// Gives each file whose names have no room in its first record more of them.
    fn divide_names(&mut self) {
        /// What a file has beside its names: its times, and its bytes elsewhere.
        const BESIDE: usize = 96 + 88;
        let mut further = Vec::new();
        for (of, place) in self.places.iter().enumerate() {
            let names = place.names..place.names + u32::from(place.count);
            let len = |name: u32| len_here("", name_len(self.text(name)));
            let beside = BESIDE + self.len_of_extended(place);
            if names.clone().map(len).sum::<usize>() + beside <= ROOM {
                continue;
            }
            let mut one = |names: u32, end: u32| {
                further.push(Further {
                    of: of as u32,
                    names,
                    count: end - names,
                    record: NONE,
                });
            };
            let (mut first, mut used) = (names.start, 0);
            for name in names.clone() {
                if used + len(name) > ROOM {
                    one(first, name);
                    (first, used) = (name, 0);
                }
                used += len(name);
            }
            one(first, names.end);
        }
        self.further = further;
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
        /// How long an entry is whose key and value have `len` bytes.
        fn entry(len: usize) -> usize {
            attribute::rounded(16 + len)
        }
        let mut next = 0;
        for index in 0..self.places.len() {
            if !self.places[index].is_folder() {
                continue;
            }
            let folder = |name: &u32| self.names[*name as usize].folder as usize;
            let first = next + self.sorted[next..].partition_point(|name| folder(name) < index);
            let count = self.sorted[first..].partition_point(|name| folder(name) == index);
            next = first + count;
            let names = &self.sorted[first..next];
            let lens = names.iter().map(|name| entry(name_len(self.text(*name))));
            let lens: Vec<usize> = lens.collect();
            let own = name_len(self.text(self.places[index].names));
            self.places[index].list = self.lists.len() as u32;
            let room = left(96 + len_here("", own), "$I30");
            self.list(Listed::Names, first as u32, &lens, room);
        }
        // Two lists share the record of the rights.
        const ROOM_FOR_ONE: usize = 256;
        let rights = self.rights.len();
        self.list(
            Listed::RightsBySum,
            0,
            &vec![entry(32); rights],
            ROOM_FOR_ONE,
        );
        self.list(
            Listed::RightsById,
            0,
            &vec![entry(24); rights],
            ROOM_FOR_ONE,
        );
        self.list(Listed::Nothing, 0, &[], ROOM_FOR_ONE);
        self.list(Listed::Quotas, 0, &[entry(52)], ROOM_FOR_ONE);
    }

    fn list(&mut self, of: Listed, first: u32, lens: &[usize], room: usize) {
        let blocks = blocks_for(lens, room);
        self.lists.push(List {
            of,
            first,
            count: lens.len() as u32,
            first_block: self.blocks.len() as u32,
            blocks: blocks.len() as u32,
            at: 0,
            map_at: 0,
        });
        self.blocks.extend(blocks);
    }

    /// Finds which file of before each is: by what tells it from others, and else by its first name.
    fn find_what_was(&mut self) {
        self.had = vec![NONE; self.places.len()];
        let Some(before) = self.before else {
            return;
        };
        let own = own::NAMES.len();
        for index in 0..own as u32 {
            self.had[index as usize] = index;
        }
        let mut taken = HashSet::new();
        for (had, place) in self.had.iter_mut().zip(&self.places).skip(own) {
            let found = before.by_id(place.id).map(Table::index_of);
            let found = found.filter(|it| before.place(*it).is_folder() == place.is_folder());
            if let Some(found) = found.filter(|it| taken.insert(*it as u32)) {
                *had = found as u32;
            }
        }
        for index in own..self.places.len() {
            if self.had[index] != NONE {
                continue;
            }
            let name = self.places[index].names;
            let folder = self.had[self.names[name as usize].folder as usize];
            if folder == NONE {
                continue;
            }
            let found = before.named(folder, self.text(name));
            let is_folder = self.places[index].is_folder();
            let found = found.filter(|it| before.place(*it as usize).is_folder() == is_folder);
            if let Some(found) = found.filter(|it| taken.insert(*it)) {
                self.had[index] = found;
            }
        }
    }

    fn give_records(&mut self) -> Result<(), String> {
        let own = own::NAMES.len();
        for (index, place) in self.places.iter_mut().enumerate().take(own) {
            place.record = match own::IN_MORE.contains(&index) {
                true => own::RECORDS_OF_MORE + (index - own::IN_MORE.start) as u32,
                false => index as u32,
            };
            place.sequence = Table::own_sequence(place.record);
        }
        let mut next = own::FIRST;
        if let Some(before) = self.before {
            next = before.record_count();
            for (place, had) in self.places.iter_mut().zip(&self.had).skip(own) {
                if *had != NONE {
                    let had = before.place(*had as usize);
                    (place.record, place.sequence) = (had.record, had.sequence);
                }
            }
            // A further record is still one of the same file, and which names it has is its own thing.
            let mut last = (NONE, 0);
            for one in &mut self.further {
                last = if last.0 == one.of {
                    (one.of, last.1 + 1)
                } else {
                    (one.of, 0)
                };
                let had = self.had[one.of as usize];
                if had != NONE {
                    one.record = before.further_record(had, last.1).unwrap_or(NONE);
                }
            }
        }
        // A record that was another file's is not given again: who knew that file would find this one.
        let places = self.places.iter_mut().map(|one| &mut one.record);
        let further = self.further.iter_mut().map(|one| &mut one.record);
        for record in places.chain(further).filter(|record| **record == NONE) {
            *record = next;
            next = next.checked_add(1).ok_or("there are too many files")?;
        }
        let had = self.before.map_or(0, Table::records);
        // Half of them are for what comes later, by the guest or by its system. Nothing keeps them.
        self.records = match next <= had {
            true => had,
            false => (next.checked_mul(2).ok_or("there are too many files")?).next_multiple_of(64),
        };
        Ok(())
    }

    fn lay_out(&mut self) -> Result<(), String> {
        let before = self.before;
        let mut next = before.map_or(0, |it| it.end());
        let mut stretches = Vec::with_capacity(self.places.len());
        // Where something is: where it was, when that is given, and else behind all others.
        let mut put = |len: u64, what: What, had: Option<u64>| {
            let count = clusters_of(len);
            if count == 0 {
                return 0;
            }
            let at = had.unwrap_or(next);
            next = next.max(at + count);
            stretches.push(Stretch { at, count, what });
            at
        };
        let records = u64::from(self.records);
        let mirror = u64::from(own::MIRRORED) * RECORD as u64;
        let bits = self.clusters.div_ceil(64) * 8;
        let was = |index: usize, len: u64| {
            let had = before.map(|it| it.place(index));
            had.filter(|had| clusters_of(had.len) == clusters_of(len))
                .map(|had| had.at)
        };
        for (index, len, what) in [
            (own::BOOT, own::BOOT_LEN, What::Boot),
            (own::RECORDS, records * RECORD as u64, What::Records),
            (own::MIRROR, mirror, What::Mirror),
            (own::LOG, own::LOG_LEN, What::Log),
            (own::CLUSTERS, bits, What::ClustersInUse),
            (own::LETTERS, 2 << 16, What::Letters),
            (own::DEFINITIONS, own::DEFINITIONS_LEN, What::Definitions),
        ] {
            let at = put(len, what, was(index, len));
            (self.places[index].len, self.places[index].at) = (len, at);
        }
        // This is where the bits of the records and the rights are, and neither has a name that says bytes.
        let same =
            |had: u64, len: u64, at: u64| (clusters_of(had) == clusters_of(len)).then_some(at);
        let had = before.and_then(|it| {
            let at = it.place(own::VOLUME).at;
            same(u64::from(it.records()) / 8, records / 8, at)
        });
        self.places[own::VOLUME].at = put(records / 8, What::RecordsInUse, had);
        let had =
            before.and_then(|it| same(it.rights_len(), self.rights_len, it.place(own::RIGHTS).at));
        self.places[own::RIGHTS].at = put(self.rights_len, What::Rights, had);

        let folders = self
            .places
            .iter()
            .enumerate()
            .filter(|(_, one)| one.is_folder());
        let of_folders = folders
            .map(|(index, _)| self.had[index])
            .collect::<Vec<_>>();
        let count = self.lists.len();
        for (number, list) in self.lists.iter_mut().enumerate() {
            let had = before.and_then(|it| match of_folders.get(number) {
                Some(&NONE) => None,
                Some(had) => Some(it.list(it.place(*had as usize).list)),
                None => Some(it.list(it.of_ntfs(count - number))),
            });
            let had = had.filter(|had| had.blocks == list.blocks);
            let blocks = u64::from(list.blocks);
            let what = What::Blocks(number as u32);
            list.at = put(blocks * BLOCK as u64, what, had.as_ref().map(|it| it.at));
            let what = What::BlocksInUse(number as u32);
            let bits = blocks.div_ceil(64) * 8;
            list.map_at = put(bits, what, had.map(|it| it.map_at));
        }
        for one in &self.further {
            let place = &self.places[one.of as usize];
            let extended = place.extended;
            let extended = self.extended.get(extended as usize);
            let extended = extended.map_or(0, len_of_extended);
            let len = len_of_list(place.count, extended);
            if len <= room_of_list(extended) || self.attributes.contains_key(&one.of) {
                continue;
            }
            let had = self.had[one.of as usize];
            let had = before.filter(|_| had != NONE).and_then(|it| {
                same(
                    it.len_of_list(had) as u64,
                    len as u64,
                    it.attributes_at(had)?,
                )
            });
            let at = put(len as u64, What::Attributes(one.of), had);
            self.attributes.insert(one.of, at);
        }
        let own = own::NAMES.len();
        for (index, place) in self.places.iter_mut().enumerate().skip(own) {
            let had = before.filter(|_| self.had[index] != NONE);
            let had = had.map(|it| it.place(self.had[index] as usize));
            // Bytes that may be others are elsewhere, so that nobody takes them for the old ones.
            let had = had.filter(|had| {
                let is_known = had.id != 0 && had.id == place.id;
                is_known && had.len == place.len && had.times.written == place.times.written
            });
            place.at = put(place.len, What::File(index as u32), had.map(|had| had.at));
        }
        if next > self.clusters {
            return Err(format!(
                "the files are {} bytes, and the volume has {}",
                next * CLUSTER,
                self.clusters * CLUSTER
            ));
        }
        stretches.sort_unstable_by_key(|one| one.at);
        self.stretches = stretches;
        Ok(())
    }

    /// Whose each record is, up to the last that is anybody's.
    fn owners(&self) -> Vec<u32> {
        let last = self.places.iter().map(|one| one.record);
        let last = last.chain(self.further.iter().map(|one| one.record)).max();
        let count = last.map_or(0, |last| last + 1);
        // Those that were somebody's are not given again, also when this table is the one of before.
        let count = count.max(self.before.map_or(0, Table::record_count));
        let mut owners = vec![FREE; count as usize];
        for (index, place) in self.places.iter().enumerate() {
            owners[place.record as usize] = index as u32;
        }
        for (index, further) in self.further.iter().enumerate() {
            owners[further.record as usize] = index as u32 | FURTHER;
        }
        owners
    }

    fn file(self) -> Vec<u8> {
        let owners = self.owners();
        let mut by_id: Vec<(u64, u32)> = (self.places.iter().enumerate())
            .filter(|(_, place)| place.id != 0)
            .map(|(index, place)| (place.id, index as u32))
            .collect();
        by_id.sort_unstable();
        let mut ends = vec![0u32];
        for one in &self.rights {
            ends.push(ends[ends.len() - 1] + one.len() as u32);
        }
        let mut ends_of_extended = vec![0u32];
        for part in (self.extended.iter()).flat_map(|one| [one.name.len(), one.value.len()]) {
            ends_of_extended.push(ends_of_extended[ends_of_extended.len() - 1] + part as u32);
        }
        let extended = self.extended.into_iter();
        let extended = extended.flat_map(|one| [one.name.into_bytes(), one.value]);
        let last = self.stretches.last().map_or(0, |one| one.at + one.count);
        let form = &self.form;
        let numbers = [
            form.sectors,
            form.before,
            form.serial,
            form.made,
            self.clusters,
            self.records.into(),
            self.rights_len,
            // Nothing new is put where something was that is gone.
            last.max(self.before.map_or(0, |it| it.end())),
        ];
        let mut into = Writer::new(MARK, LISTS);
        into.list(numbers);
        into.list(form.name.bytes());
        into.list(form.letters.iter().copied());
        into.list(self.places);
        into.list(self.names);
        into.list(self.texts.into_bytes());
        into.list(self.sorted);
        into.list(self.lists);
        into.list(self.blocks);
        into.list(self.further);
        into.list(self.attributes.keys().copied());
        into.list(self.attributes.values().copied());
        into.list(ends);
        into.list(self.rights.into_iter().flatten());
        into.list(self.places_of_rights.iter().map(|(at, _)| *at));
        into.list(self.by_sum);
        into.list(self.stretches);
        into.list(owners);
        into.list(by_id.iter().map(|(id, _)| *id));
        into.list(by_id.iter().map(|(_, index)| *index));
        into.list(ends_of_extended);
        into.list(extended.flatten());
        into.done()
    }
}

/// Bytes have rows of their own only where they are text or rights.
const _: () = assert!(<u8 as Row>::LEN == 1);
