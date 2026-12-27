//! The kernel and the libraries it names, in the guest's memory: each where it stands, with the addresses
//! in it that its own file lists filled in, and nothing else changed.

use std::collections::{BTreeSet, HashMap};

use crate::api_sets::{is_set, ApiSets};
use crate::bytes::u64_at;
use crate::hive::Hive;
use crate::pe::{put_word, Export, Image, Import, SymbolsOf, Wanted};
use crate::release::{self, Release};
use crate::space::{Space, KERNEL};
use crate::Result;
use dsx_memory::{Access, PAGE};

/// The library that has the list of API sets.
const API_SETS: &str = "apisetschema.dll";
/// The part of the kernel with the code that it has every image find right behind itself.
const BEHIND: &str = "KSCP";
/// The longest way from a name to what it stands for, through libraries that give another's.
const FARTHEST: usize = 8;

/// Where the files come from.
pub trait Files {
    /// The file `name` of the installed system, in small letters. `None` when it has none.
    fn file(&self, name: &str) -> Option<Vec<u8>>;

    /// Which release the system is, by what its settings say, or why it is not started.
    fn release(&self) -> Result<Release> {
        const SOFTWARE: &str = "software";
        let settings = self.file(SOFTWARE);
        let settings = settings.ok_or_else(|| format!("the installed system has no {SOFTWARE}"))?;
        let settings = Hive::read(&settings).map_err(|why| format!("{SOFTWARE}: {why}"))?;
        release::of(&settings)
    }

    /// Which folder below the system's own has the file `name`: `system32` or `system32\drivers`.
    fn folder(&self, name: &str) -> &'static str {
        let _ = name;
        "system32"
    }

    /// The file `name` as a program that the guest's kernel is to run, itself or beside it. `None` when there is none,
    /// and an error for one that is not the system's maker's.
    fn program(&self, name: &str) -> Result<Option<Program>> {
        Ok(self.file(name).map(Program::unchecked))
    }

    /// The driver whose file is at `path` below the system's folder, as the settings say it, in the same way.
    fn driver(&self, path: &str) -> Result<Option<Program>> {
        let name = path.rsplit('\\').next().unwrap_or(path);
        self.program(&name.to_ascii_lowercase())
    }
}

/// A program's file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Program {
    pub bytes: Vec<u8>,
    /// It was found to be the system's maker's.
    pub is_checked: bool,
}

impl Program {
    pub fn unchecked(bytes: Vec<u8>) -> Program {
        Program {
            bytes,
            is_checked: false,
        }
    }
}

/// What became of a driver that was asked for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Place {
    /// It is this one of the libraries.
    At(usize),
    Missing,
    /// It is not to be started, and why.
    Refused(String),
}

/// A library that stands in the guest's memory.
#[derive(Debug, Clone)]
pub struct Library {
    /// Its file's name, in small letters.
    pub name: String,
    /// Its file, below the folder of the system, by the name that it was asked for: as an import or as the settings
    /// write it, and not as the disk does. The kernel tells the name so, as every loader does: `WDFLDR.SYS` is on the
    /// disk as `WdfLdr.sys`.
    pub path: String,
    /// It is there only because another one asked for it: the settings do not have it begin.
    pub is_asked_for: bool,
    /// It was found to be the system's maker's.
    pub is_checked: bool,
    /// Its maker built it so that it is not to run unless its signature was looked at.
    pub asks_for_check: bool,
    /// Which of them it asks for something.
    pub asks: Vec<usize>,
    /// The kernel's address of it.
    pub base: u64,
    pub len: u32,
    pub entry: u64,
    /// Where its sections begin in it, in their order.
    pub sections: Vec<u32>,
    /// Which file of symbols belongs to it.
    pub symbols: Option<SymbolsOf>,
    exports: HashMap<Wanted, Export>,
}

impl Library {
    /// The address of what it gives as `name` itself.
    pub fn export(&self, name: &str) -> Option<u64> {
        match self.exports.get(&Wanted::Name(name.to_owned()))? {
            Export::At(at) => Some(self.base + u64::from(*at)),
            Export::Of(..) => None,
        }
    }
}

/// All of them, the kernel first.
#[derive(Debug)]
pub struct Linked {
    pub libraries: Vec<Library>,
    /// The API sets that this system has nothing for. The addresses that were to lead there are 0.
    pub absent: Vec<String>,
    /// The list of the API sets, as the system has it. The kernel looks there for its programs.
    pub sets: Vec<u8>,
    /// How many bytes of addresses are left free behind each of them, for the kernel to put code of its own
    /// there.
    pub behind: u32,
    /// What became of each driver that was asked for.
    pub drivers: Vec<Place>,
}

impl Linked {
    /// All that those at `first` ask for, and what that asks for, but for the kernel and what only it asks for.
    pub fn asked_by(&self, first: &[usize]) -> BTreeSet<usize> {
        const KERNEL: usize = 0;
        let mut found = BTreeSet::new();
        let mut next = first.to_vec();
        while let Some(index) = next.pop() {
            let asks = self.libraries.get(index).map(|one| &one.asks[..]);
            for one in asks.unwrap_or_default() {
                if *one != KERNEL && found.insert(*one) {
                    next.push(*one);
                }
            }
        }
        found
    }
}

/// A library whose addresses are not all filled in yet.
struct Loading {
    library: Library,
    at: u64,
    bytes: Vec<u8>,
    imports: Vec<Import>,
    rights: Vec<(u32, u32, Access)>,
}

struct Linker<'a, 'm> {
    space: &'a mut Space<'m>,
    files: &'a dyn Files,
    sets: Option<ApiSets>,
    loaded: Vec<Loading>,
    /// How many of them have their addresses.
    filled: usize,
    /// As in [`Linked`].
    absent: Vec<String>,
    /// As in [`Linked`].
    behind: u32,
}

/// A library's name without its ending: how one names another it gives something of.
fn stem(name: &str) -> &str {
    name.rsplit_once('.').map_or(name, |(stem, _)| stem)
}

/// Puts the kernel `kernel` and every library that it needs into `space`.
pub fn link(space: &mut Space<'_>, kernel: &str, files: &dyn Files) -> Result<Linked> {
    link_with(space, kernel, &[], files)
}

/// As [`link`], with the drivers whose files are at `drivers` below the system's folder and what those need.
pub fn link_with(
    space: &mut Space<'_>,
    kernel: &str,
    drivers: &[&str],
    files: &dyn Files,
) -> Result<Linked> {
    let sets = (files.program(API_SETS)?)
        .map(|file| ApiSets::read(&file.bytes).map_err(|why| format!("{API_SETS}: {why}")))
        .transpose()?;
    let mut linker = Linker {
        space,
        files,
        sets,
        loaded: Vec::new(),
        filled: 0,
        absent: Vec::new(),
        behind: 0,
    };
    linker.library(kernel)?;
    linker.fill()?;
    // Each driver with what it asks for right behind it, as in the list of every running system. What two of them
    // ask for is behind the first.
    let mut places = Vec::new();
    for path in drivers {
        places.push(linker.driver(path)?);
        linker.fill()?;
    }
    let mut libraries = Vec::new();
    for one in linker.loaded {
        linker.space.put(one.at, &one.bytes)?;
        for (at, len, access) in one.rights {
            let (address, at) = (one.library.base + u64::from(at), one.at + u64::from(at));
            linker.space.map(address, at, len.into(), access)?;
        }
        libraries.push(one.library);
    }
    Ok(Linked {
        libraries,
        absent: linker.absent,
        sets: linker.sets.map(|sets| sets.list).unwrap_or_default(),
        behind: linker.behind,
        drivers: places,
    })
}

/// Whether there is what the second one of a function is for, by the numbers that the kernel's image has for it.
/// What a number means is told by the functions that its image has for it.
fn has(number: u32) -> bool {
    /// Long runs of bytes are written fast by one instruction. It is asked for `memset` alone here.
    #[cfg(target_arch = "x86_64")]
    const FAST_BYTES: u32 = 0;
    /// The choice is made at all. The kernel finds out by a function whose second one says so, and does not
    /// start with a loader that did not make it.
    const CHOSEN: u32 = 315;
    match number {
        CHOSEN => true,
        #[cfg(target_arch = "x86_64")]
        FAST_BYTES => {
            // SAFETY: every processor of 64 bits has the instruction, and answers for this leaf.
            #[allow(unused_unsafe)]
            let said = unsafe { std::arch::x86_64::__cpuid_count(7, 0) };
            said.ebx & 1 << 9 != 0
        }
        // The rest is for kinds of processors that copy pages in another way, and for guards that the
        // kernel has not turned on. The first one of each function is right on every processor.
        _ => false,
    }
}

impl Linker<'_, '_> {
    /// Fills in the addresses of all that do not have them. Those that are named on the way come behind, and have
    /// their turn as well.
    fn fill(&mut self) -> Result<()> {
        while self.filled < self.loaded.len() {
            let index = self.filled;
            for import in std::mem::take(&mut self.loaded[index].imports) {
                let address = self.address(&import.library, &import.wanted);
                let address = address.map_err(|why| {
                    let whose = &self.loaded[index].library.name;
                    format!(
                        "{whose} asks for {} of {}: {why}",
                        import.wanted, import.library
                    )
                })?;
                let one = &mut self.loaded[index];
                let at = import.at as usize;
                if let Some((whose, address)) = address {
                    if !one.library.asks.contains(&whose) {
                        one.library.asks.push(whose);
                    }
                    put_word(&mut one.bytes, at, address);
                    continue;
                }
                // The image has a function of its own there for a system that has nothing for the set, and calls it
                // without asking. Where it has none, what is there is no address.
                let own = u64_at(&one.bytes, at).unwrap_or(0);
                let inside = own.checked_sub(one.library.base);
                if !inside.is_some_and(|inside| inside < one.library.len.into()) {
                    put_word(&mut one.bytes, at, 0);
                }
                if !self.absent.contains(&import.library) {
                    self.absent.push(import.library);
                }
            }
            self.filled += 1;
        }
        Ok(())
    }

    /// Where the library `name` is among the loaded ones. It is loaded when it is not. `None` for an API
    /// set that this system has nothing for.
    fn library(&mut self, asked: &str) -> Result<Option<usize>> {
        let mut asked = asked.to_owned();
        let mut name = asked.to_ascii_lowercase();
        if is_set(&name) {
            let sets = self.sets.as_ref();
            let sets = sets.ok_or_else(|| format!("the installed system has no {API_SETS}"))?;
            match sets.library(&name) {
                Some(library) => {
                    name = library.to_ascii_lowercase();
                    asked = library.to_owned();
                }
                None => return Ok(None),
            }
        }
        let known = (self.loaded.iter()).position(|one| stem(&one.library.name) == stem(&name));
        if known.is_some() {
            return Ok(known);
        }
        if stem(&name) == name {
            name.push_str(".dll");
            asked.push_str(".dll");
        }
        let file = self.files.program(&name)?;
        let file = file.ok_or_else(|| format!("the installed system has no {name}"))?;
        let path = format!(r"{}\{asked}", self.files.folder(&name));
        let index = self.add(&name, path, &file)?;
        // Nobody asked for the first one, the kernel. A loader has the next two for itself in any case, and the system
        // does not say of them that another one asked.
        let is_own = index == 0 || matches!(stem(&name), "hal" | "kdcom");
        self.loaded[index].library.is_asked_for = !is_own;
        Ok(Some(index))
    }

    /// Where the driver whose file is at `path` is among the loaded ones, once it is.
    fn driver(&mut self, path: &str) -> Result<Place> {
        let name = path
            .rsplit('\\')
            .next()
            .unwrap_or(path)
            .to_ascii_lowercase();
        // The kernel's libraries are drivers as well, some of them, and nothing is there twice.
        let known = self.loaded.iter().position(|one| one.library.name == name);
        if let Some(known) = known {
            // It is one of the settings' own, whoever asked for it before: the kernel begins it as a driver. A library
            // alone cannot be begun again, which stops the first session where that one is dxgkrnl.
            self.loaded[known].library.is_asked_for = false;
            return Ok(Place::At(known));
        }
        match self.files.driver(path) {
            Ok(Some(file)) => self.add(&name, path.to_owned(), &file).map(Place::At),
            Ok(None) => Ok(Place::Missing),
            Err(why) => Ok(Place::Refused(why)),
        }
    }

    fn add(&mut self, name: &str, path: String, file: &Program) -> Result<usize> {
        let one = self.load(name, path, &file.bytes);
        let mut one = one.map_err(|why| format!("{name}: {why}"))?;
        one.library.is_checked = file.is_checked;
        self.loaded.push(one);
        Ok(self.loaded.len() - 1)
    }

    fn load(&mut self, name: &str, path: String, file: &[u8]) -> Result<Loading> {
        let image = Image::read(file)?;
        if self.loaded.is_empty() {
            let own = image.sections.iter().find(|one| one.name == BEHIND);
            self.behind = own.map_or(0, |own| own.len.next_multiple_of(PAGE as u32));
        }
        let behind = self.behind.into();
        let at = self.space.take_image(image.len.into(), behind)?;
        let base = KERNEL + at;
        let mut bytes = image.laid_out();
        // Before the addresses are changed: these lists are of places in the image.
        let (imports, exports) = (image.imports(&bytes)?, image.exports(&bytes)?);
        let symbols = image.symbols(&bytes);
        image.relocate(&mut bytes, base)?;
        if self.loaded.is_empty() {
            image.choose_functions(&mut bytes, &has)?;
        }
        let mut random = [0; 8];
        getrandom::getrandom(&mut random).map_err(|why| format!("random numbers: {why}"))?;
        image.put_cookie(&mut bytes, base, u64::from_le_bytes(random))?;
        // The header is there to be read, as after every loader.
        let mut rights = vec![(0, PAGE as u32, Access::READ)];
        let sections = image.sections.iter();
        // As it is handed over, the kernel writes to its constants too, and takes that right from itself
        // once it has its own tables.
        rights.extend(sections.map(|section| {
            let access = Access {
                write: true,
                ..section.access
            };
            (section.at, section.len, access)
        }));
        Ok(Loading {
            library: Library {
                name: name.to_owned(),
                path,
                is_asked_for: false,
                is_checked: false,
                asks_for_check: image.asks_for_check,
                asks: Vec::new(),
                base,
                len: image.len,
                entry: base + u64::from(image.entry),
                sections: image.sections.iter().map(|section| section.at).collect(),
                symbols,
                exports,
            },
            at,
            bytes,
            imports,
            rights,
        })
    }

    /// The address of `wanted` in `library`, or in the one that it names for it, behind which one that is.
    fn address(&mut self, library: &str, wanted: &Wanted) -> Result<Option<(usize, u64)>> {
        let (mut library, mut wanted) = (library.to_owned(), wanted.clone());
        for _ in 0..FARTHEST {
            let Some(index) = self.library(&library)? else {
                return Ok(None);
            };
            let one = &self.loaded[index].library;
            match one.exports.get(&wanted) {
                Some(Export::At(at)) if *at < one.len => {
                    return Ok(Some((index, one.base + u64::from(*at))))
                }
                Some(Export::Of(other, name)) => {
                    (library, wanted) = (other.clone(), name.clone());
                }
                _ => return Err(format!("{} does not have {wanted}", one.name)),
            }
        }
        Err("each library names another one for it".to_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pe::NO_COOKIE;
    use crate::space::Space;
    use crate::testing::program::{Gives, Program, CODE, DATA};
    use crate::testing::Files;
    use dsx_memory::Pool;

    fn files() -> Files {
        let kernel = Program {
            base: 0x1_4000_0000,
            code: vec![0xC3; 32],
            data: vec![(
                0x100,
                (0x1_4000_0000 + u64::from(DATA)).to_le_bytes().to_vec(),
            )],
            addresses: vec![DATA + 0x100],
            imports: vec![("HAL.dll", vec!["Far", "#1"])],
            exports: vec![("KeOwn", Gives::At(CODE + 8))],
            symbols: Some([7; 16]),
            cookie: Some(DATA + 0x400),
            choices: Vec::new(),
        };
        let hal = Program {
            base: 0x1_8000_0000,
            code: vec![0xC3; 16],
            exports: vec![
                ("Early", Gives::At(CODE + 4)),
                // It is the kernel's own, by the name of a library without its ending.
                ("Far", Gives::Of("ntoskrnl.KeOwn")),
            ],
            ..Program::default()
        };
        Files([("ntoskrnl.exe", kernel.file()), ("hal.dll", hal.file())].into())
    }

    #[test]
    fn w_fr1_the_kernel_and_its_libraries_know_each_other_and_nothing_else_of_them_changed() {
        let files = files();
        let memory = Pool::create(32 << 20).unwrap();
        let mut space = Space::new(&memory).unwrap();
        let linked = link(&mut space, "ntoskrnl.exe", &files).unwrap();
        let names: Vec<_> = linked.libraries.iter().map(|one| &*one.name).collect();
        assert_eq!(names, ["ntoskrnl.exe", "hal.dll"]);
        // By the name that the kernel's import has.
        assert_eq!(linked.libraries[1].path, r"system32\HAL.dll");
        let asked: Vec<_> = linked
            .libraries
            .iter()
            .map(|one| one.is_asked_for)
            .collect();
        assert_eq!(asked, [false, false]);
        assert!(linked.absent.is_empty());
        let (kernel, hal) = (&linked.libraries[0], &linked.libraries[1]);
        let symbols = kernel.symbols.as_ref().unwrap();
        assert_eq!(symbols.name, "own.pdb");
        assert_eq!(symbols.key(), format!("{}1", "07".repeat(16)));
        assert_eq!(kernel.entry, kernel.base + u64::from(CODE));
        assert_eq!(kernel.export("KeOwn"), Some(kernel.base + 0x1008));
        assert_eq!(hal.export("Far"), None);
        let word = |address: u64| {
            let mut word = [0; 8];
            let at = space.find(address).unwrap().unwrap();
            memory.read(at, &mut word).unwrap();
            u64::from_le_bytes(word)
        };
        let data = kernel.base + u64::from(DATA);
        assert_eq!(word(data), kernel.base + 0x1008);
        assert_eq!(word(data + 8), hal.base + 0x1004);
        assert_eq!(word(data + 0x100), data);

        // Every other byte in memory is as the file has it.
        let file = &files.0["ntoskrnl.exe"];
        let image = Image::read(file).unwrap();
        let mut bytes = image.laid_out();
        let mut there = vec![0; bytes.len()];
        for (page, into) in there.chunks_mut(PAGE as usize).enumerate() {
            let at = space.find(kernel.base + page as u64 * PAGE).unwrap();
            // A page of the image that is no section's is not there.
            if let Some(at) = at {
                memory.commit(at, into.len() as u64).unwrap();
                memory.read(at, into).unwrap();
            }
        }
        let secret = word(data + 0x400);
        assert!(secret != 0 && secret != NO_COOKIE && secret >> 48 == 0);
        let header = 0x80 + 24 + 24;
        // The last two are the cookie's address and the cookie.
        let told = kernel.base + 0x3000;
        let address = (0..0x200)
            .map(|at| told + at * 8)
            .find(|at| word(*at) == data + 0x400);
        let address = (address.unwrap() - kernel.base) as usize;
        for changed in [header, 0x2000, 0x2008, 0x2100, address, 0x2400] {
            bytes[changed..changed + 8].fill(0);
            there[changed..changed + 8].fill(0);
        }
        assert!(bytes == there);
    }

    #[test]
    fn w_fr1_what_a_driver_asks_for_is_right_behind_it_and_is_told_from_a_driver_of_the_settings() {
        let one = |asks: &'static [&'static str]| Program {
            base: 0x1_4000_0000,
            code: vec![0xC3; 32],
            imports: asks.iter().map(|name| (*name, vec!["Own"])).collect(),
            exports: vec![("Own", Gives::At(CODE))],
            ..Program::default()
        };
        let files = Files(
            [
                ("ntoskrnl.exe", one(&[]).file()),
                ("a.sys", one(&["SHARED.SYS", "c.sys"]).file()),
                ("b.sys", one(&["shared.sys"]).file()),
                ("c.sys", one(&[]).file()),
                ("shared.sys", one(&[]).file()),
            ]
            .into(),
        );
        let memory = Pool::create(64 << 20).unwrap();
        let mut space = Space::new(&memory).unwrap();
        let drivers = ["d\\A.sys", "d\\B.sys", "d\\none.sys", "d\\C.sys"];
        let linked = link_with(&mut space, "ntoskrnl.exe", &drivers, &files).unwrap();
        let found = linked.libraries.iter();
        let found: Vec<_> = found.map(|one| (&*one.path, one.is_asked_for)).collect();
        assert_eq!(
            found,
            [
                (r"system32\ntoskrnl.exe", false),
                (r"d\A.sys", false),
                (r"system32\SHARED.SYS", true),
                // Another one asked for it before the settings did, and it is a driver of theirs all the same.
                (r"system32\c.sys", false),
                (r"d\B.sys", false),
            ]
        );
        assert_eq!(
            linked.drivers,
            [Place::At(1), Place::At(4), Place::Missing, Place::At(3)]
        );
        assert_eq!(linked.asked_by(&[1]), [2, 3].into());
        assert_eq!(linked.asked_by(&[4]), [2].into());
        assert!(linked.asked_by(&[3]).is_empty());
    }

    /// A library that only names what others give has no address of its own, and so no list of them. A file
    /// whose list was taken out says so itself.
    #[test]
    fn w_fr1_a_file_without_a_list_of_addresses_stands_anywhere_unless_the_list_was_taken_out() {
        const HEAD: usize = 0x80;
        let mut hal = files().0.remove("hal.dll").unwrap();
        // Its place and its length in the header.
        hal[HEAD + 24 + 112 + 5 * 8..][..8].fill(0);
        let image = Image::read(&hal).unwrap();
        let mut bytes = image.laid_out();
        image.relocate(&mut bytes, KERNEL).unwrap();
        let mut as_built = image.laid_out();
        as_built[HEAD + 24 + 24..][..8].copy_from_slice(&KERNEL.to_le_bytes());
        assert!(bytes == as_built, "only the header says where it stands");
        hal[HEAD + 22] |= 1;
        let image = Image::read(&hal).unwrap();
        let why = image.relocate(&mut image.laid_out(), KERNEL).unwrap_err();
        assert!(why.contains("built to"), "{why}");
    }

    #[test]
    fn w_fr1_the_kernels_calls_lead_to_the_functions_that_its_file_has_for_them() {
        const CHOSEN: u32 = 315;
        let words = |all: &[u32]| {
            all.iter()
                .flat_map(|it| it.to_le_bytes())
                .collect::<Vec<_>>()
        };
        // Two functions with a call each, at the bytes 1 and 6 of the code. The first is another one when it is
        // chosen at all, and the second only with something that nobody has.
        let question = |number: u32| {
            let node = |no: u16, yes: u16, value: u32| {
                [
                    &no.to_le_bytes()[..],
                    &yes.to_le_bytes(),
                    &value.to_le_bytes(),
                ]
                .concat()
            };
            [
                words(&[1, 24]),
                node(2, 1, number),
                node(1, 1, 0),
                node(0, 0, 0),
            ]
            .concat()
        };
        let function = |of: u32, asked: u32, other: u32, call: u32| {
            let mut told = words(&[CODE + of, asked, 4, 12, CODE + other, CODE, 12]);
            told.extend((1u16 << 12 | call as u16).to_le_bytes());
            told.extend([0; 2]);
            told
        };
        let functions = [function(16, 0, 32, 1), function(24, 32, 40, 6)].concat();
        let mut entry = words(&[functions.len() as u32]);
        entry.extend(functions);
        entry.extend([question(CHOSEN), question(359)].concat());
        let mut list = words(&[1, 12 + entry.len() as u32, 7, 0, entry.len() as u32]);
        list.extend(&entry);

        let code = vec![0xE8, 11, 0, 0, 0, 0xE8, 14, 0, 0, 0];
        let kernel = Program {
            base: 0x1_4000_0000,
            code: code.clone(),
            choices: list,
            ..Program::default()
        };
        let files = Files([("ntoskrnl.exe", kernel.file())].into());
        let memory = Pool::create(32 << 20).unwrap();
        let mut space = Space::new(&memory).unwrap();
        let linked = link(&mut space, "ntoskrnl.exe", &files).unwrap();
        let at = linked.libraries[0].base + u64::from(CODE) - KERNEL;
        let mut read = vec![0; code.len()];
        memory.read(at, &mut read).unwrap();
        // From behind the first call to the byte 32, and the second as it was.
        let mut expected = code;
        expected[1] = 27;
        assert_eq!(read, expected);
        // A list that is wrong is an error, and nothing outside the image is written.
        for wrong in (0..kernel.choices.len()).step_by(4) {
            let mut kernel = Program {
                base: 0x1_4000_0000,
                code: read.clone(),
                choices: kernel.choices.clone(),
                ..Program::default()
            };
            kernel.choices[wrong..wrong + 4].fill(0xFF);
            let file = kernel.file();
            let image = Image::read(&file).unwrap();
            let _ = image.choose_functions(&mut image.laid_out(), &|_| true);
        }
    }

    #[test]
    fn w_fr1_an_image_keeps_its_own_function_where_nothing_stands_for_a_set() {
        const BASE: u64 = 0x1_4000_0000;
        let own = BASE + u64::from(CODE) + 8;
        let kernel = Program {
            base: BASE,
            code: vec![0xC3; 32],
            // The first has a function of the image's in its place, and the second only what names it.
            data: vec![(0, own.to_le_bytes().to_vec())],
            addresses: vec![DATA],
            imports: vec![("ext-ms-win-none-l1-1-0.dll", vec!["Has", "HasNot"])],
            ..Program::default()
        };
        // A list of sets, with none in it.
        let empty = [6u32, 0, 0, 0, 28, 0, 0];
        let sets = Program {
            base: BASE,
            code: vec![0xC3],
            data: vec![(
                0,
                empty.iter().flat_map(|word| word.to_le_bytes()).collect(),
            )],
            ..Program::default()
        };
        let mut sets = sets.file();
        let name = sets.windows(6).position(|it| it == b".data\0").unwrap();
        sets[name..name + 8].copy_from_slice(b".apiset\0");
        let files = Files([("ntoskrnl.exe", kernel.file()), (API_SETS, sets)].into());
        let memory = Pool::create(32 << 20).unwrap();
        let mut space = Space::new(&memory).unwrap();
        let linked = link(&mut space, "ntoskrnl.exe", &files).unwrap();
        assert_eq!(linked.absent, ["ext-ms-win-none-l1-1-0.dll"]);
        let base = linked.libraries[0].base;
        let mut slots = [0; 16];
        let at = base + u64::from(DATA) - KERNEL;
        memory.read(at, &mut slots).unwrap();
        assert_eq!(u64_at(&slots, 0), Some(base + u64::from(CODE) + 8));
        assert_eq!(u64_at(&slots, 8), Some(0));
    }

    #[test]
    fn w_fr1_what_is_missing_is_named() {
        let memory = Pool::create(32 << 20).unwrap();
        let why = |files: Files| {
            let mut space = Space::new(&memory).unwrap();
            link(&mut space, "ntoskrnl.exe", &files).unwrap_err()
        };
        let mut without = files();
        without.0.remove("hal.dll");
        assert!(why(without).contains("no hal.dll"));
        let mut other = files();
        let hal = Program {
            base: 0x1_8000_0000,
            code: vec![0xC3],
            ..Program::default()
        };
        other.0.insert("hal.dll", hal.file());
        let said = why(other);
        assert!(said.contains("Far") && said.contains("hal.dll"), "{said}");
        let set = Program {
            base: 0x1_4000_0000,
            code: vec![0xC3],
            imports: vec![("api-ms-win-none-l1-1-0.dll", vec!["A"])],
            ..Program::default()
        };
        let said = why(Files([("ntoskrnl.exe", set.file())].into()));
        assert!(said.contains(API_SETS), "{said}");
    }

    #[test]
    fn x_nfr7_a_program_file_that_is_cut_off_or_wrong_is_an_error() {
        let whole = files().0.remove("ntoskrnl.exe").unwrap();
        let read = |file: &[u8]| -> Result<()> {
            let image = Image::read(file)?;
            let mut bytes = image.laid_out();
            image.imports(&bytes)?;
            image.exports(&bytes)?;
            image.symbols(&bytes);
            image.relocate(&mut bytes, KERNEL)
        };
        assert_eq!(read(&whole), Ok(()));
        // The last section is shorter than its place in the file.
        for len in (0..whole.len() - 0x200).step_by(16) {
            assert!(read(&whole[..len]).is_err(), "{len}");
        }
        for at in (0..whole.len()).step_by(4) {
            // A length of the whole image is taken as it is, up to a limit.
            for word in [u32::MAX, 0x7FFF_FFF8, 0x4FFC] {
                let mut wrong = whole.clone();
                wrong[at..at + 4].copy_from_slice(&word.to_le_bytes());
                let _ = read(&wrong);
            }
        }
    }
}
