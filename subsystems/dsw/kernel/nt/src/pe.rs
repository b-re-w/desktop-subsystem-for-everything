//! A program file of the guest's (PE32+, x86-64), as its public specification describes it: its
//! sections, the addresses in it that are to be filled in, and the names it asks for and gives.
//!
//! A file comes from outside, so every number in it may be wrong. A wrong one is an error with its
//! reason, and never a read or a write past what it is about.

use crate::bytes::{array, part, place, text, u16_at, u32_at, u64_at};
use crate::Result;
use dsx_memory::{Access, PAGE};
use std::collections::HashMap;

const X86_64: u16 = 0x8664;
/// Of what a file says of itself: its list of addresses was taken out.
const LIST_TAKEN_OUT: u16 = 1;
const PE32_PLUS: u16 = 0x20B;

// The directories, by their number.
const EXPORTS: usize = 0;
const IMPORTS: usize = 1;
const RELOCATIONS: usize = 5;
const DEBUG: usize = 6;
const LOADING: usize = 10;

/// What a file has where its cookie goes: the number by which its code sees that a stack was written over.
pub const NO_COOKIE: u64 = 0x2B99_2DDF_A232;

/// The longest image that is taken: many times the kernel, and little enough to be read at once.
const LONGEST: u32 = 256 << 20;

/// A part of an image with rights of its own.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Section {
    pub name: String,
    /// Where it is in the image, and how many bytes it has there.
    pub at: u32,
    pub len: u32,
    /// The bytes of the file that it begins with. The rest are zeros.
    from: usize,
    has: usize,
    pub access: Access,
}

/// What an image asks a library for.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Wanted {
    Name(String),
    Number(u16),
}

impl std::fmt::Display for Wanted {
    fn fmt(&self, to: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Wanted::Name(name) => to.write_str(name),
            Wanted::Number(number) => write!(to, "number {number}"),
        }
    }
}

/// An address that is to be filled in with one of another library's.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Import {
    pub library: String,
    pub wanted: Wanted,
    /// Where in the image the address goes.
    pub at: u32,
}

/// What a library gives under a name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Export {
    /// It is at this place in the image.
    At(u32),
    /// It is another library's, under the name that follows.
    Of(String, Wanted),
}

/// Which file of symbols belongs to an image.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SymbolsOf {
    pub id: [u8; 16],
    /// How often the file was written anew.
    pub age: u32,
    pub name: String,
}

impl SymbolsOf {
    /// What its maker's server of symbols knows it by: the first three numbers of the id, which have their
    /// highest byte last in a file, and the rest as it is.
    pub fn key(&self) -> String {
        let id = &self.id;
        let order = [3, 2, 1, 0, 5, 4, 7, 6, 8, 9, 10, 11, 12, 13, 14, 15];
        let id: String = order.map(|at| format!("{:02X}", id[at])).concat();
        format!("{id}{:X}", self.age)
    }
}

/// The bit of the header for it: `IMAGE_DLLCHARACTERISTICS_FORCE_INTEGRITY`.
const ONLY_CHECKED: u16 = 0x80;

/// A program file.
#[derive(Debug)]
pub struct Image<'a> {
    file: &'a [u8],
    /// Where it was built to stand.
    pub base: u64,
    /// How many bytes it has in memory.
    pub len: u32,
    /// Where it begins to run, as a place in the image.
    pub entry: u32,
    pub sections: Vec<Section>,
    /// Its maker built it so that it is not to run unless its signature was looked at.
    pub asks_for_check: bool,
    machine: u16,
    headers: u32,
    directories: Vec<(u32, u32)>,
    /// Where the header has the address the image stands at.
    base_at: usize,
    /// The list of its addresses was taken out, so nobody can put it anywhere else.
    fixed: bool,
}

/// The calls that `entry` lists of functions of which another one is chosen: the place of each distance, and the
/// function it is to lead to. `None` for a list that is not whole.
fn chosen(entry: &[u8], has: &dyn Fn(u32) -> bool) -> Option<Vec<(u32, u32)>> {
    /// A distance of 32 bits, counted from behind it.
    const DISTANCE: u16 = 1;
    let len = place(entry, 0)?;
    let (functions, questions) = (part(entry, 4, len)?, 4 + len);
    let mut found = Vec::new();
    let mut at = 0;
    while at < functions.len() {
        let [asked, others, calls] = [4, 8, 12].map(|field| place(functions, at + field));
        let (others, calls) = (others?, calls?);
        let targets = part(functions, at + 16, others)?;
        let list = part(functions, at + 16 + others, calls)?;
        at += 16 + others + calls;
        let Some(which) = answer(entry, questions.checked_add(asked?)?, has)? else {
            continue;
        };
        let to = u32_at(targets, which.checked_mul(4)?)?;
        let mut from = 0;
        while from < list.len() {
            let (page, len) = (u32_at(list, from)?, place(list, from + 4)?);
            for index in (8..len).step_by(2) {
                let place = u16_at(list, from + index)?;
                match place >> 12 {
                    // It only fills the list up.
                    0 => {}
                    DISTANCE => found.push((page.checked_add(u32::from(place & 0xFFF))?, to)),
                    _ => return None,
                }
            }
            from += len.max(8);
        }
    }
    Some(found)
}

/// Goes through the questions at `at` of `entry`: each is the number of what is asked for, and leads to one more
/// for no and for yes. One that leads to itself is the answer, the number of the function, and one that leads
/// back to the first is that it stays the one that it is, which is `None` inside.
fn answer(entry: &[u8], at: usize, has: &dyn Fn(u32) -> bool) -> Option<Option<usize>> {
    const FORM: u32 = 1;
    if u32_at(entry, at)? != FORM {
        return None;
    }
    let all = part(entry, at + 8, place(entry, at + 4)?)?;
    let mut index = 0usize;
    // Each is asked once at most.
    for _ in 0..=all.len() / 8 {
        let node = part(all, index.checked_mul(8)?, 8)?;
        let (no, yes) = (usize::from(u16_at(node, 0)?), usize::from(u16_at(node, 2)?));
        let value = u32_at(node, 4)?;
        if no == yes {
            return Some((no == index).then_some(value as usize));
        }
        index = if has(value) { yes } else { no };
    }
    None
}

/// A cookie of `random`. Its highest 16 bits are zeros, which stop whoever writes over it as a text, and it is
/// neither nothing nor the number of a file without one.
fn cookie(random: u64) -> u64 {
    match random & 0xFFFF_FFFF_FFFF {
        0 | NO_COOKIE => NO_COOKIE + 1,
        cookie => cookie,
    }
}

fn cut<T>(found: Option<T>, what: &str) -> Result<T> {
    found.ok_or_else(|| format!("{what} is cut off or lies outside the file"))
}

impl<'a> Image<'a> {
    pub fn read(file: &'a [u8]) -> Result<Image<'a>> {
        let image = Self::of_any(file)?;
        if image.machine != X86_64 {
            let machine = image.machine;
            return Err(format!("it is for another processor ({machine:#x})"));
        }
        Ok(image)
    }

    /// As [`Image::read`], also one for another processor, whose code nobody runs here.
    pub fn of_any(file: &'a [u8]) -> Result<Image<'a>> {
        let read = |found: Option<u32>| cut(found, "the header");
        if file.get(..2) != Some(b"MZ") {
            return Err("it is no program file".to_owned());
        }
        let head = read(u32_at(file, 0x3C))? as usize;
        if array(file, head) != Some(*b"PE\0\0") {
            return Err("it is no program file of this system".to_owned());
        }
        let short = |at: usize| cut(u16_at(file, at), "the header");
        let machine = short(head + 4)?;
        let (count, options_len) = (short(head + 6)?, short(head + 20)?);
        let fixed = short(head + 22)? & LIST_TAKEN_OUT != 0;
        let options = head + 24;
        let asks_for_check = short(options + 70)? & ONLY_CHECKED != 0;
        if short(options)? != PE32_PLUS {
            return Err("it is no program of 64 bits".to_owned());
        }
        let base_at = options + 24;
        let base = cut(u64_at(file, base_at), "the header")?;
        let [entry, grain, len, headers] = [16, 32, 56, 60].map(|at| u32_at(file, options + at));
        let (len, headers) = (read(len)?, read(headers)?);
        if read(grain)? as u64 % PAGE != 0 || len > LONGEST || headers > len {
            return Err(format!(
                "its {len} bytes cannot be put into pages of their own"
            ));
        }
        let entry = read(entry)?;
        if entry >= len {
            return Err("it begins outside itself".to_owned());
        }
        if base_at + 8 > headers as usize {
            return Err("its header is shorter than what it says".to_owned());
        }
        let number = read(u32_at(file, options + 108))?.min(16) as usize;
        let directories = (0..number)
            .map(|index| {
                let at = options + 112 + index * 8;
                Ok((read(u32_at(file, at))?, read(u32_at(file, at + 4))?))
            })
            .collect::<Result<_>>()?;
        let sections = (0..usize::from(count))
            .map(|index| section(file, options + usize::from(options_len) + index * 40, len))
            .collect::<Result<_>>()?;
        cut(part(file, 0, headers as usize), "the header")?;
        Ok(Image {
            file,
            base,
            len,
            entry,
            sections,
            asks_for_check,
            machine,
            headers,
            directories,
            base_at,
            fixed,
        })
    }

    /// The image as it is in memory where it was built to stand, with nothing filled in.
    pub fn laid_out(&self) -> Vec<u8> {
        let mut bytes = vec![0; self.len as usize];
        let headers = self.headers as usize;
        bytes[..headers].copy_from_slice(&self.file[..headers]);
        for section in &self.sections {
            let from = &self.file[section.from..section.from + section.has];
            bytes[section.at as usize..][..section.has].copy_from_slice(from);
        }
        bytes
    }

    fn directory(&self, number: usize) -> Option<(usize, usize)> {
        let (at, len) = *self.directories.get(number)?;
        (len != 0).then_some((at as usize, len as usize))
    }

    /// Has the code of the image `bytes` call the second one of the functions that the file has more than once,
    /// where the processor and the start have what that one is for (`has`, by the numbers of the file's maker).
    /// The file lists every such call and, for each function, the questions that lead to the one to call.
    /// How many calls were changed.
    ///
    /// A loader does this to the kernel's own image. The kernel does it to every other image itself.
    pub fn choose_functions(&self, bytes: &mut [u8], has: &dyn Fn(u32) -> bool) -> Result<usize> {
        // Where the list is: how far in a section, and the number of the section from 1 on.
        const LIST: usize = 0xE0;
        const SECTION: usize = 0xE4;
        const FORM: u32 = 1;
        const CHOICES: u64 = 7;
        let wrong =
            || "its list of functions to choose from is cut off or of a new form".to_owned();
        let Some((at, _)) = self.directory(LOADING) else {
            return Ok(0);
        };
        if place(bytes, at).ok_or_else(wrong)? < SECTION + 2 {
            return Ok(0);
        }
        let inside = place(bytes, at + LIST).ok_or_else(wrong)?;
        let section = u16_at(bytes, at + SECTION).ok_or_else(wrong)?;
        let Some(section) = usize::from(section).checked_sub(1) else {
            return Ok(0);
        };
        let section = self.sections.get(section).ok_or_else(wrong)?.at as usize;
        let list = section.checked_add(inside).ok_or_else(wrong)?;
        if u32_at(bytes, list) != Some(FORM) {
            return Err(wrong());
        }
        let len = place(bytes, list + 4).ok_or_else(wrong)?;
        let all = part(bytes, list + 8, len).ok_or_else(wrong)?.to_vec();
        let mut changed = 0;
        let mut at = 0;
        while at < all.len() {
            let kind = u64_at(&all, at).ok_or_else(wrong)?;
            let len = place(&all, at + 8).ok_or_else(wrong)?;
            let entry = part(&all, at + 12, len).ok_or_else(wrong)?;
            at += 12 + len;
            if kind == CHOICES {
                for (place, to) in chosen(entry, has).ok_or_else(wrong)? {
                    // The distance is counted from behind it.
                    let distance = to.wrapping_sub(place).wrapping_sub(4);
                    let into = bytes.get_mut(place as usize..place as usize + 4);
                    into.ok_or_else(wrong)?
                        .copy_from_slice(&distance.to_le_bytes());
                    changed += 1;
                }
            }
        }
        Ok(changed)
    }

    /// The first thing of the kind `kind` that the image keeps beside its code.
    pub fn resource<'b>(&self, bytes: &'b [u8], kind: u32) -> Option<&'b [u8]> {
        const KEPT: usize = 2;
        const BELOW: u32 = 1 << 31;
        let (top, _) = self.directory(KEPT)?;
        // Lists of lists: by kind, by number and by language.
        let first = |at: usize, wanted: Option<u32>| -> Option<u32> {
            let named = usize::from(u16_at(bytes, at + 12)?);
            let count = named + usize::from(u16_at(bytes, at + 14)?);
            let mut entries = (0..count).map(|index| at + 16 + index * 8);
            let found = entries.find(|entry| wanted.is_none() || u32_at(bytes, *entry) == wanted);
            u32_at(bytes, found? + 4)
        };
        let (mut wanted, mut at) = (Some(kind), top);
        for _ in 0..3 {
            let found = first(at, wanted.take())?;
            at = top.checked_add((found & !BELOW) as usize)?;
            if found & BELOW == 0 {
                break;
            }
        }
        part(bytes, place(bytes, at)?, place(bytes, at + 4)?)
    }

    /// Puts `random` where the image `bytes`, which stands at `base`, keeps its cookie. Its loader does so for
    /// every image, or everybody knows the number that is to be a secret. Nothing is changed in one that
    /// has none, or that brought a number of its own.
    pub fn put_cookie(&self, bytes: &mut [u8], base: u64, random: u64) -> Result<()> {
        // Where the address of the cookie is among what the file tells its loader.
        const COOKIE: usize = 88;
        let Some((at, _)) = self.directory(LOADING) else {
            return Ok(());
        };
        // An older file tells less, and says how much.
        let told = cut(place(bytes, at), "what it tells its loader")?;
        if told < COOKIE + 8 {
            return Ok(());
        }
        let address = cut(u64_at(bytes, at + COOKIE), "what it tells its loader")?;
        if address == 0 {
            return Ok(());
        }
        let place = usize::try_from(address.wrapping_sub(base)).ok();
        let held = place.and_then(|place| Some((place, u64_at(bytes, place)?)));
        let (place, held) = cut(held, "its cookie")?;
        if held == NO_COOKIE {
            put_word(bytes, place, cookie(random));
        }
        Ok(())
    }

    /// Changes the addresses in the image `bytes` to those it has when it stands at `to`: exactly the
    /// places that the file lists for this.
    pub fn relocate(&self, bytes: &mut [u8], to: u64) -> Result<()> {
        let moved = to.wrapping_sub(self.base);
        if moved != 0 {
            if self.fixed {
                return Err("it can only stand where it was built to".to_owned());
            }
            // One without a list has no address of its own in it, as a library that only names others'.
            let (mut at, len) = self.directory(RELOCATIONS).unwrap_or_default();
            let end = at + len;
            while at < end {
                let cut = || cut(None::<()>, "the list of addresses").unwrap_err();
                let page = u32_at(bytes, at).ok_or_else(cut)?;
                let len = place(bytes, at + 4).ok_or_else(cut)?;
                if len < 8 || at + len > end {
                    return Err(cut());
                }
                for index in (8..len & !1).step_by(2) {
                    let entry = u16_at(bytes, at + index).ok_or_else(cut)?;
                    match entry >> 12 {
                        // It only fills the list up.
                        0 => {}
                        10 => {
                            let place = page as usize + usize::from(entry & 0xFFF);
                            let old = u64_at(bytes, place).ok_or_else(cut)?;
                            put_word(bytes, place, old.wrapping_add(moved));
                        }
                        kind => return Err(format!("an address of a kind unknown here ({kind})")),
                    }
                }
                at += len;
            }
        }
        // The header says where the image stands, as after every loader.
        put_word(bytes, self.base_at, to);
        Ok(())
    }

    /// What the image in `bytes` asks other libraries for.
    pub fn imports(&self, bytes: &[u8]) -> Result<Vec<Import>> {
        let mut found = Vec::new();
        let Some((mut at, _)) = self.directory(IMPORTS) else {
            return Ok(found);
        };
        let read = |at: usize| cut(place(bytes, at), "the list of imports");
        loop {
            let (names, library, first) = (read(at)?, read(at + 12)?, read(at + 16)?);
            if library == 0 || first == 0 {
                return Ok(found);
            }
            let library = cut(text(bytes, library), "the name of a library")?;
            // One without a list of names has them where the addresses go.
            let names = if names == 0 { first } else { names };
            for index in 0.. {
                let entry = cut(u64_at(bytes, names + index * 8), "the list of imports")?;
                if entry == 0 {
                    break;
                }
                let wanted = if entry >> 63 != 0 {
                    Wanted::Number(entry as u16)
                } else {
                    let name = text(bytes, (entry & 0x7FFF_FFFF) as usize + 2);
                    Wanted::Name(cut(name, "the name of an import")?.to_owned())
                };
                let at = first + index * 8;
                cut(part(bytes, at, 8), "the list of imports")?;
                found.push(Import {
                    library: library.to_owned(),
                    wanted,
                    at: at as u32,
                });
            }
            at += 20;
        }
    }

    /// Everything that the image in `bytes` gives others.
    pub fn exports(&self, bytes: &[u8]) -> Result<HashMap<Wanted, Export>> {
        let mut found = HashMap::new();
        let Some((list, list_len)) = self.directory(EXPORTS) else {
            return Ok(found);
        };
        let read = |at: usize| cut(place(bytes, at), "the list of exports");
        let [first, count, named, places, names, numbers] =
            [16, 20, 24, 28, 32, 36].map(|at| read(list + at));
        let (first, count, places) = (first?, count?, places?);
        let export = |index: usize| -> Result<Option<Export>> {
            let at = read(places + index * 4)?;
            if !(list..list + list_len).contains(&at) {
                return Ok((at != 0).then_some(Export::At(at as u32)));
            }
            let name = cut(text(bytes, at), "the name of an export")?;
            let (library, name) = cut(name.rsplit_once('.'), "the name of an export")?;
            let wanted = match name.strip_prefix('#') {
                Some(number) => {
                    let number = number.parse();
                    Wanted::Number(number.map_err(|_| format!("an export named {name}"))?)
                }
                None => Wanted::Name(name.to_owned()),
            };
            Ok(Some(Export::Of(library.to_owned(), wanted)))
        };
        cut(
            part(bytes, places, count.saturating_mul(4)),
            "the list of exports",
        )?;
        for index in 0..count {
            if let (Some(export), Ok(number)) = (export(index)?, u16::try_from(first + index)) {
                found.insert(Wanted::Number(number), export);
            }
        }
        let (named, names, numbers) = (named?, names?, numbers?);
        for index in 0..named {
            let name = cut(
                text(bytes, read(names + index * 4)?),
                "the name of an export",
            )?;
            let number = cut(u16_at(bytes, numbers + index * 2), "the list of exports")?;
            if usize::from(number) >= count {
                return Err(format!("{name} is no export of it"));
            }
            if let Some(export) = export(number.into())? {
                found.insert(Wanted::Name(name.to_owned()), export);
            }
        }
        Ok(found)
    }

    /// Which file of symbols its maker made with it.
    pub fn symbols(&self, bytes: &[u8]) -> Option<SymbolsOf> {
        let (at, len) = self.directory(DEBUG)?;
        (at..(at + len).min(bytes.len()))
            .step_by(28)
            .find_map(|at| {
                // What a debugger is told of a file of symbols, and that in its newer form.
                if u32_at(bytes, at + 12)? != 2 {
                    return None;
                }
                let told = place(bytes, at + 20)?;
                let known = array(bytes, told) == Some(*b"RSDS");
                Some(SymbolsOf {
                    id: array(bytes, told + 4).filter(|_| known)?,
                    age: u32_at(bytes, told + 20)?,
                    name: text(bytes, told + 24)?.to_owned(),
                })
            })
    }
}

/// Puts `word` at `at` of an image in memory, which has it.
pub fn put_word(bytes: &mut [u8], at: usize, word: u64) {
    bytes[at..at + 8].copy_from_slice(&word.to_le_bytes());
}

fn section(file: &[u8], at: usize, image: u32) -> Result<Section> {
    let header = cut(part(file, at, 40), "the list of sections")?;
    let read = |at: usize| cut(u32_at(header, at), "the list of sections");
    let name = String::from_utf8_lossy(&header[..8]);
    let name = name.trim_end_matches('\0').to_owned();
    let (in_memory, at, in_file, from) = (read(8)?, read(12)?, read(16)?, read(20)?);
    let flags = read(36)?;
    // A section may leave out how long it is in memory.
    let len = if in_memory == 0 { in_file } else { in_memory };
    let fits = at.checked_add(len).is_some_and(|end| end <= image);
    if !fits || u64::from(at) % PAGE != 0 {
        return Err(format!("its section {name} lies outside the image"));
    }
    let (from, has) = (from as usize, in_file.min(len) as usize);
    if has != 0 {
        cut(part(file, from, has), &format!("its section {name}"))?;
    }
    Ok(Section {
        name,
        at,
        len,
        from: if has == 0 { 0 } else { from },
        has,
        access: Access {
            write: flags >> 31 != 0,
            execute: flags >> 29 & 1 != 0,
            ..Access::READ
        },
    })
}
