//! The guest's disk on a computer without a Windows of its own: made of the files of an image that the user has. They stay
//! in the image, and a part of one is unpacked when the guest reads it. Nothing of them is copied beside it.
//!
//! What is kept is where each file has its place ([`Table`]), by what each is known in the image, and the files that are
//! the guest's own from the beginning ([`OfImage`]). An image never changes, so this is made once. The guest wrote to its
//! disk by the places it has then, so they stay as long as what it wrote.

use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use dsw_nt::linked::Files;
use dsw_volume::letters;
use dsw_volume::table::Table;
use dsw_volume::tree::{Contents, Name, Node, Times, Tree, Which, TOP};
use dsw_volume::volume::Volume;
use dsx_files::bytes::Bytes;

use crate::first::{self, form, keep_table, open_table, Coming, First, Found, Says};
use crate::given::{self, below, Given, OfImage};
use crate::image::wim::{Sum, Told};
use crate::image::{Image, System};
use crate::parts::made::{alone, put};
use crate::rights::Rights;

/// What says which table there is, and of which image.
const STATE: &str = "state";
const TABLE: &str = "table-";
/// What each file is known by in the image, one behind the other by their numbers ([`Node::id`]), which begin at 1.
const SUMS: &str = "sums-";
const GIVEN: &str = "given-";
const ALONE: &str = "making";
/// Raised when the same image is to give another table.
const VERSION: u32 = 1;
const SUM: usize = size_of::<Sum>();

/// The disk for a guest that uses the system `edition` of the image at `image`, which is kept in `folder`.
pub struct Disk {
    image: PathBuf,
    edition: String,
    folder: PathBuf,
}

/// Which table there is: its number, the image that it is of, and what it was given.
#[derive(Debug, Clone, PartialEq, Eq)]
struct State {
    number: u64,
    image: String,
    given: String,
}

impl State {
    fn read(folder: &Path) -> Option<State> {
        let text = fs::read_to_string(folder.join(STATE)).ok()?;
        let mut words = text.split_whitespace();
        (words.next()?.parse() == Ok(VERSION)).then_some(())?;
        Some(State {
            number: words.next()?.parse().ok()?,
            image: words.next()?.to_owned(),
            given: words.next()?.to_owned(),
        })
    }

    fn write(&self, folder: &Path) -> io::Result<()> {
        let text = format!("{VERSION} {} {} {}", self.number, self.image, self.given);
        put(&folder.join(STATE), text.as_bytes())
    }
}

/// The files of the disk, where they are: in the image, or beside the table.
pub struct Held {
    system: System<Mutex<File>>,
    sums: Box<dyn Bytes>,
    given: PathBuf,
    open: Mutex<HashMap<Which, Arc<Mutex<File>>>>,
}

impl Contents for Held {
    fn read(&self, table: &Table, file: Which, at: u64, into: &mut [u8]) -> io::Result<()> {
        let node = table.node(file);
        if let Some(index) = node.id.checked_sub(1) {
            let mut sum = Sum::default();
            self.sums.read(index * SUM as u64, &mut sum)?;
            return self.system.read_at(&sum, at, into);
        }
        let found = {
            let mut open = self.open.lock().unwrap_or_else(PoisonError::into_inner);
            match open.get(&file) {
                Some(known) => Arc::clone(known),
                None => {
                    let path = table.path(file);
                    let found = File::open(below(&self.given, &path));
                    let found = found.map_err(|why| {
                        io::Error::new(why.kind(), format!("{path} of the guest's disk: {why}"))
                    })?;
                    let found = Arc::new(Mutex::new(found));
                    open.insert(file, Arc::clone(&found));
                    found
                }
            }
        };
        found.read(at, into)
    }
}

impl Disk {
    pub fn new(image: PathBuf, edition: String, folder: PathBuf) -> Disk {
        Disk {
            image,
            edition,
            folder,
        }
    }

    fn kept(&self, why: impl std::fmt::Display) -> String {
        format!("keeping the disk in {}: {why}", self.folder.display())
    }

    fn file(&self, kind: &str, number: u64) -> PathBuf {
        self.folder.join(format!("{kind}{number}"))
    }

    fn system(&self) -> io::Result<System<Mutex<File>>> {
        Image::open(&self.image)?.system(&self.edition)
    }

    /// What tells this image, and its system, from every other.
    fn identity(&self) -> Result<String, String> {
        let file = File::open(&self.image).and_then(|file| crate::identity::of(&file));
        let file = file.map_err(|why| format!("{}: {why}", self.image.display()))?;
        Ok(format!("{file}/{}", self.edition).replace(char::is_whitespace, "-"))
    }

    /// The disk for a guest, which gets ready beside what the caller goes on with. What an earlier guest wrote to it is
    /// there. `says` is told what goes on, by another thread.
    pub fn first(self, says: impl Fn(&str) + Send + Sync + 'static) -> Result<First<Held>, String> {
        fs::create_dir_all(&self.folder).map_err(|why| self.kept(why))?;
        let pinned = first::pinned(&self.folder);
        let pinned = pinned.map_err(|why| first::not_open(&self.folder, &why))?;
        // Nobody else has these two while this guest is there.
        let written = first::written_by_guest(&self.folder)?;
        let image = self.identity()?;
        let state = State::read(&self.folder);
        let is_its = |number: u64| {
            let mut state = state.iter();
            state.any(|state| state.number == number && state.image == image)
        };
        if pinned.is_some_and(|number| !is_its(number)) {
            return Err(format!(
                "the guest's disk in {} is not of the image {} as it is now: remove that folder to begin anew",
                self.folder.display(),
                self.image.display()
            ));
        }
        let given = OfImage::state();
        // A guest that wrote goes on with the files that it was given then.
        let state = state
            .filter(|state| state.image == image && (pinned.is_some() || state.given == given));
        let table = state.as_ref().map(|state| state.number);
        let known = table.and_then(|number| open_table(&self.file(TABLE, number)).ok()?);
        let known = known.map(|table| (table.sectors(), table.serial()));
        let number = table.filter(|_| known.is_some());
        if pinned.is_some() && number.is_none() {
            return Err(self.kept("the table that the guest wrote by is not whole"));
        }
        let folder = self.folder.clone();
        let coming = Coming::new(says, move |says| match number {
            Some(number) => self.volume(number),
            None => self.make(
                State {
                    number: 0,
                    image,
                    given,
                },
                says,
            ),
        });
        First::open(folder, coming, known, written)
    }

    fn volume(&self, number: u64) -> Found<Held> {
        let table = open_table(&self.file(TABLE, number)).map_err(|why| self.kept(why))?;
        let table = table.ok_or_else(|| self.kept("its table is not whole"))?;
        let failed = |why: io::Error| format!("{}: {why}", self.image.display());
        let sums = File::open(self.file(SUMS, number)).map_err(|why| self.kept(why))?;
        let contents = Held {
            system: self.system().map_err(failed)?,
            sums: Box::new(Mutex::new(sums)),
            given: self.file(GIVEN, number),
            open: Mutex::default(),
        };
        Ok((Volume { table, contents }, number))
    }

    /// Makes the table and keeps it, as `state` says, with a number that none before had.
    fn make(&self, state: State, says: Says<'_>) -> Found<Held> {
        let failed = |why: io::Error| format!("{}: {why}", self.image.display());
        let _alone = alone(&self.folder.join(ALONE), says).map_err(|why| self.kept(why))?;
        says("finding the files of the image's system for the guest's disk: once");
        let number = self.numbers().max().unwrap_or(0) + 1;
        let system = self.system().map_err(failed)?;
        let files = OfImage::files(&system, says)?;
        let instead: HashSet<String> = files.iter().map(|(path, _)| path.to_lowercase()).collect();
        let listed = listed(&system, &instead).map_err(failed)?;
        says(&format!(
            "{} files and folders with {} names, and {} that lead elsewhere are not there",
            listed.tree.nodes.len(),
            listed.tree.names.len(),
            listed.links
        ));
        let mut tree = listed.tree;
        let folder = self.file(GIVEN, number);
        given::put(&files, &folder).map_err(|why| self.kept(why))?;
        let given = Given {
            places: Vec::new(),
            files,
        };
        given::add(&mut tree, &given, &folder)?;
        let form = form(&tree, &self.folder, system.file(letters::FILE))?;
        let table = Table::file(tree, form, None)?;
        put(&self.file(SUMS, number), &listed.sums.concat()).map_err(|why| self.kept(why))?;
        keep_table(&table, &self.file(TABLE, number)).map_err(|why| self.kept(why))?;
        drop(table);
        let state = State { number, ..state };
        state.write(&self.folder).map_err(|why| self.kept(why))?;
        // No guest wrote by any of these, or there would be nothing to make.
        for old in self.numbers().filter(|one| *one != number) {
            let _ = fs::remove_file(self.file(TABLE, old));
            let _ = fs::remove_file(self.file(SUMS, old));
            let _ = fs::remove_dir_all(self.file(GIVEN, old));
        }
        self.volume(number)
    }

    fn numbers(&self) -> impl Iterator<Item = u64> {
        let entries = fs::read_dir(&self.folder).into_iter().flatten().flatten();
        entries.filter_map(|entry| {
            let name = entry.file_name();
            name.to_string_lossy().strip_prefix(TABLE)?.parse().ok()
        })
    }
}

/// What an image has for a disk.
struct Listed {
    tree: Tree,
    sums: Vec<Sum>,
    /// How many names were left out that only lead to another place.
    links: usize,
}

/// Owned by the system, which may do all there, as administrators may. Everybody may read: what the top folder has whose
/// image says nothing of it.
fn open_to_read() -> Vec<u8> {
    const SYSTEM: &[u8] = &[1, 1, 0, 0, 0, 0, 0, 5, 18, 0, 0, 0];
    const ADMINISTRATORS: &[u8] = &[1, 2, 0, 0, 0, 0, 0, 5, 32, 0, 0, 0, 0x20, 2, 0, 0];
    const USERS: &[u8] = &[1, 2, 0, 0, 0, 0, 0, 5, 32, 0, 0, 0, 0x21, 2, 0, 0];
    const ALL: u32 = 0x1F_01FF;
    const READS: u32 = 0x12_00A9;
    /// It is for what is in it as well.
    const BELOW: u8 = 3;
    let rules = [(ALL, SYSTEM), (ALL, ADMINISTRATORS), (READS, USERS)];
    let rules: Vec<u8> = (rules.iter())
        .flat_map(|(may, whom)| {
            let len = (8 + whom.len()) as u16;
            let [low, high] = len.to_le_bytes();
            [&[0, BELOW, low, high], &may.to_le_bytes()[..], whom].concat()
        })
        .collect();
    let len = (8 + rules.len()) as u16;
    let list = [&[2, 0], &len.to_le_bytes()[..], &[3, 0, 0, 0], &rules].concat();
    // The first number is its form, and the next says that there is a list and that all of it is in one piece.
    let mut all = vec![1, 0, 4, 0x80];
    let at = [
        20,
        20 + SYSTEM.len() as u32,
        0,
        20 + 2 * SYSTEM.len() as u32,
    ];
    all.extend(at.into_iter().flat_map(u32::to_le_bytes));
    all.extend([SYSTEM, SYSTEM, &list].concat());
    all
}

/// The files of `system`, but for those at the paths `instead`, in small letters, which the disk has others for.
fn listed<B: crate::image::Bytes>(
    system: &System<B>,
    instead: &HashSet<String>,
) -> io::Result<Listed> {
    /// A name that leads to another place, such as the one of a folder that is called otherwise today.
    const LEADS: u32 = 0x400;
    let (all, rights) = system.all()?;
    let count = rights.len() as u32;
    let mut tree = Tree {
        rights,
        ..Tree::default()
    };
    let mut made: HashMap<(u32, bool), u32> = HashMap::new();
    let mut sums = Vec::new();
    // Which one each became. Those of a folder that is not there are not there either.
    let mut became: Vec<Option<Which>> = Vec::with_capacity(all.len());
    let mut paths: HashMap<usize, String> = HashMap::new();
    // By what the names of a file have in common.
    let mut files: HashMap<u64, Which> = HashMap::new();
    let mut links = 0;
    for (index, one) in all.iter().enumerate() {
        let is_top = index == 0;
        let above = if is_top {
            Some(TOP)
        } else {
            became[one.folder]
        };
        let Some(above) = above.filter(|_| is_top || one.attributes & LEADS == 0) else {
            links += usize::from(one.attributes & LEADS != 0);
            became.push(None);
            continue;
        };
        let path = match paths.get(&one.folder).filter(|above| !above.is_empty()) {
            Some(above) => format!(r"{above}\{}", one.name.to_lowercase()),
            None => one.name.to_lowercase(),
        };
        if !one.is_folder && instead.contains(&path) {
            became.push(None);
            continue;
        }
        let known = files
            .get(&one.link)
            .filter(|_| one.link != 0 && !one.is_folder);
        let which = match known.copied() {
            Some(known) => known,
            None => {
                let which = tree.nodes.len() as Which;
                let rights = match one.rights.filter(|number| *number < count) {
                    Some(number) => number,
                    None if is_top => {
                        tree.rights.push(open_to_read());
                        tree.rights.len() as u32 - 1
                    }
                    None => {
                        let above = tree.nodes[above as usize].rights;
                        match made.get(&(above, one.is_folder)) {
                            Some(known) => *known,
                            None => {
                                let of = Rights::read(&tree.rights[above as usize]);
                                let of = of.ok_or_else(|| {
                                    io::Error::other("the rights of a folder in it are cut off")
                                })?;
                                tree.rights.push(of.below(None, one.is_folder).bytes());
                                let number = tree.rights.len() as u32 - 1;
                                made.insert((above, one.is_folder), number);
                                number
                            }
                        }
                    }
                };
                tree.nodes
                    .push(node(system, one, rights, sums.len() as u64 + 1)?);
                sums.push(one.sum);
                if one.link != 0 && !one.is_folder {
                    files.insert(one.link, which);
                }
                which
            }
        };
        if one.is_folder {
            paths.insert(index, path);
        }
        became.push(Some(which));
        if !is_top {
            tree.names.push(Name {
                folder: above,
                of: which,
                name: one.name.clone(),
            });
        }
    }
    Ok(Listed { tree, sums, links })
}

fn node<B: crate::image::Bytes>(
    system: &System<B>,
    one: &Told,
    rights: u32,
    id: u64,
) -> io::Result<Node> {
    let [made, read, written] = one.times;
    Ok(Node {
        is_folder: one.is_folder,
        len: match one.is_folder {
            true => 0,
            false => system.len_of(&one.sum)?,
        },
        attributes: one.attributes,
        times: Times {
            made,
            written,
            changed: written,
            read,
        },
        rights,
        extended: None,
        id,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::given::SYSTEM;
    use crate::image::made;
    use dsw_nt::disk::Disk as _;

    const EDITION: &str = "Professional";

    /// An image with a system of our own, in a folder of the test's.
    struct Top(PathBuf);

    impl Top {
        fn new(name: &str) -> Top {
            let top = std::env::temp_dir().join(format!("dsw-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&top);
            fs::create_dir_all(&top).unwrap();
            Top(top)
        }

        fn image(&self, more: Vec<(&'static str, Vec<u8>)>) -> PathBuf {
            let mut files = vec![
                ("Windows/System32/l_intl.nls", made::letters()),
                ("Windows/System32/config/SYSTEM", dsw_nt::made::system()),
                ("Windows/System32/long.dll", made::long()),
                ("Windows/System32/none.txt", Vec::new()),
                ("Users/Default/words.txt", b"words".to_vec()),
            ];
            files.extend(more);
            let path = self.0.join("image.iso");
            fs::write(&path, made::image(&[(EDITION, files)])).unwrap();
            path
        }

        fn disk(&self) -> Disk {
            let folder = self.0.join("disk");
            Disk::new(self.0.join("image.iso"), EDITION.to_owned(), folder)
        }
    }

    impl Drop for Top {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn holds(disk: &First<Held>, path: &str) -> Option<Vec<u8>> {
        let files = disk.files().unwrap();
        let found = files.iter().find(|one| one.path.ends_with(path))?;
        Some(disk.take(found).unwrap())
    }

    #[test]
    fn w_fr4_a_disk_is_made_of_an_image_and_has_its_files_and_settings_of_its_own() {
        let top = Top::new("of-image");
        top.image(Vec::new());
        let disk = top.disk().first(|_| {}).unwrap();
        // As NTFS says it itself, out of the bytes of the disk alone.
        assert!(holds(&disk, r"System32\long.dll").unwrap() == made::long());
        assert_eq!(holds(&disk, r"Users\Default\words.txt").unwrap(), b"words");
        assert_eq!(holds(&disk, "none.txt").unwrap(), b"");
        // The guest's own settings are there once, and they are those of a first start.
        let files = disk.files().unwrap();
        let systems = files.iter().filter(|one| one.path.ends_with(SYSTEM));
        assert_eq!(systems.count(), 1);
        let settings = disk.settings().unwrap().unwrap();
        assert!(dsw_nt::disk::is_first_start(&settings).unwrap());
        assert!(holds(&disk, r"config\SAM").is_some(), "accounts to be made");

        // What it writes is there the next time, and nothing is made again.
        let why = top.disk().first(|_| {}).err().unwrap();
        assert!(why.contains("already running"), "{why}");
        let at = disk.len() / 2 / 4096 * 4096;
        disk.write(at, &[7; 4096]).unwrap();
        disk.keep().unwrap();
        drop(disk);
        let disk = top
            .disk()
            .first(|line| assert!(!line.contains("once"), "{line}"));
        let disk = disk.unwrap();
        let mut read = [0; 512];
        disk.read(at, &mut read).unwrap();
        assert_eq!(read, [7; 512]);
        assert!(holds(&disk, r"System32\long.dll").unwrap() == made::long());
        drop(disk);

        // Another image is not what the guest's disk is of.
        top.image(vec![("Windows/more.txt", b"more".to_vec())]);
        let why = top.disk().first(|_| {}).err().unwrap();
        assert!(why.contains("remove that folder"), "{why}");
        for name in [first::DATA, first::MARKS] {
            fs::remove_file(top.0.join("disk").join(name)).unwrap();
        }
        let disk = top.disk().first(|_| {}).unwrap();
        assert_eq!(holds(&disk, r"Windows\more.txt").unwrap(), b"more");
    }

    #[test]
    fn w_fr4_rights_of_a_top_folder_that_the_image_says_nothing_of_are_whole() {
        let bytes = open_to_read();
        let rights = Rights::read(&bytes).unwrap();
        // The same again, in the order that this library writes them in.
        let again = rights.bytes();
        assert_eq!(again.len(), bytes.len());
        assert_eq!(Rights::read(&again).unwrap().bytes(), again);
        let below = rights.below(None, false).bytes();
        assert!(Rights::read(&below).is_some());
    }

    /// A kernel's function reads the disk as the driver does, in a compartment.
    #[cfg(all(target_arch = "x86_64", any(windows, target_os = "linux")))]
    #[test]
    #[ignore = "needs a hypervisor of the host's"]
    fn w_fr4_code_out_of_an_image_reads_the_disk_that_is_made_of_it() {
        use dsw_nt::start::{function, run_from, Ended};
        use dsw_nt::testing::program::{Gives, Program, CODE};
        use dsw_volume::disk::BEFORE;
        use dsw_volume::SECTOR;
        let top = Top::new("code-of-image");
        // Room on the stack for a sector: `sub rsp, 0x208`, `mov r9, rsp`, `in eax, 0xE6`, then the first 8 bytes of it or
        // what went wrong: `test eax, eax`, `jnz` over `mov rax, [rsp]`, `add rsp, 0x208`, `ret`.
        let code = vec![
            0x48, 0x81, 0xEC, 8, 2, 0, 0, 0x49, 0x89, 0xE1, 0xE5, 0xE6, 0x85, 0xC0, 0x75, 4, 0x48,
            0x8B, 0x04, 0x24, 0x48, 0x81, 0xC4, 8, 2, 0, 0, 0xC3,
        ];
        let own = Program {
            base: 0x1_8000_0000,
            code,
            exports: vec![("Reads", Gives::At(CODE))],
            ..Program::default()
        };
        top.image(vec![("Windows/System32/hal.dll", own.file())]);
        let disk = top.disk().first(|_| {}).unwrap();
        let system = top.disk().system().unwrap();
        let memory = dsx_memory::Pool::create(64 << 20).unwrap();
        // The first sector of the volume.
        let given = [1, BEFORE * SECTOR, 512];
        let ready = function(&memory, &system, "hal.dll", "Reads", &given).unwrap();
        let ran = run_from(&memory, &ready.start, None, Some(&disk), None, None, None).unwrap();
        let Ended::Returned(word) = ran.ended else {
            panic!("{ran:#x?}");
        };
        assert_eq!(&word.to_le_bytes()[3..], b"NTFS ");
    }
}
