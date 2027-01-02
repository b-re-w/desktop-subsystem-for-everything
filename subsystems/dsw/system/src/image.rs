//! The files of a system in the image that its maker gives (`.iso`), read where they are.
//!
//! The image is a disk of the form that DVDs have ([`udf`]), and on it is a file with the installed systems
//! of every edition ([`wim`]), each file of them packed ([`lzx`]). Nothing is unpacked beside it: a file is
//! read out of the image when it is asked for. All of it is read here, on every host alike, without a
//! program of the host's and without its administrator.

mod lzx;
pub mod udf;
pub mod wim;

use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::Path;
use std::sync::{Mutex, PoisonError};

use dsw_nt::linked::{Files, Program};

use wim::{Edition, Installed};

/// Where the installed systems are in the image.
const INSTALLED: [&str; 2] = ["sources", "install.wim"];
/// The same in a form that this does not read, which the maker's own tool for USB drives writes.
const OTHERWISE: [&str; 2] = ["sources", "install.esd"];

/// Bytes that are read from any place on: those of a file, or whatever else gives a stretch when it is
/// asked for one. Nothing here asks for more than it uses, and every file is asked for at once.
pub trait Bytes {
    /// Fills `into` with what is at `at`. An error when there is less.
    fn read(&self, at: u64, into: &mut [u8]) -> io::Result<()>;

    fn take(&self, at: u64, len: usize) -> io::Result<Vec<u8>> {
        let mut bytes = vec![0; len];
        self.read(at, &mut bytes)?;
        Ok(bytes)
    }
}

impl Bytes for Mutex<File> {
    fn read(&self, at: u64, into: &mut [u8]) -> io::Result<()> {
        let mut file = self.lock().unwrap_or_else(PoisonError::into_inner);
        file.seek(SeekFrom::Start(at))?;
        file.read_exact(into)
    }
}

impl<B: Bytes + ?Sized> Bytes for Box<B> {
    fn read(&self, at: u64, into: &mut [u8]) -> io::Result<()> {
        (**self).read(at, into)
    }
}

impl Bytes for Vec<u8> {
    fn read(&self, at: u64, into: &mut [u8]) -> io::Result<()> {
        let from = usize::try_from(at).ok().and_then(|at| self.get(at..));
        let from = from.and_then(|from| from.get(..into.len()));
        into.copy_from_slice(from.ok_or(io::ErrorKind::UnexpectedEof)?);
        Ok(())
    }
}

/// An error about an image that is not what it should be.
fn wrong(why: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, why.into())
}

/// The systems of an image.
pub struct Image<B: Bytes>(Installed<udf::Stretches<B>>);

impl Image<Mutex<File>> {
    pub fn open(path: &Path) -> io::Result<Self> {
        Image::of(Mutex::new(File::open(path)?))
    }
}

impl<B: Bytes> Image<B> {
    pub fn of(bytes: B) -> io::Result<Self> {
        let disk = udf::Disk::read(&bytes)?;
        let Some(file) = disk.find(&bytes, &INSTALLED)? else {
            let why = match disk.find(&bytes, &OTHERWISE)? {
                Some(_) => {
                    "its systems are in install.esd, which only the maker's tool for USB drives writes: \
                     get the image (ISO) itself"
                }
                None => "it is no image that a system is installed from",
            };
            return Err(wrong(why));
        };
        Ok(Self(Installed::read(file.of(bytes))?))
    }

    /// The systems it has.
    pub fn editions(&self) -> &[Edition] {
        &self.0.editions
    }

    /// The files of the edition that calls itself `id`, in whichever case.
    pub fn system(self, id: &str) -> io::Result<System<B>> {
        let mut found = self.editions().iter();
        let found = found.position(|one| one.id.eq_ignore_ascii_case(id));
        let Some(index) = found else {
            let all: Vec<&str> = self.editions().iter().map(|one| &*one.id).collect();
            return Err(wrong(format!(
                "the image has no {id}, but {}",
                all.join(", ")
            )));
        };
        let tree = self.0.tree(index)?;
        Ok(System {
            image: self,
            tree,
            is_makers: false,
        })
    }
}

/// The files of one system of an image.
pub struct System<B: Bytes> {
    image: Image<B>,
    tree: wim::Tree,
    /// The image was found to be its maker's, by the sum of all of it. Each file that is read out of it is compared
    /// with the sum that it has in there.
    pub is_makers: bool,
}

/// Where a start looks, as in a folder of an installed system. The settings here are the maker's own, of a
/// system that nobody used yet.
const PLACES: [&[&str]; 6] = [
    &["Windows", "System32"],
    &["Windows", "System32", "drivers"],
    &["Windows", "System32", "config"],
    &["Windows", "INF"],
    &["Windows", "apppatch"],
    // What a new user begins with.
    &["Users", "Default"],
];

impl<B: Bytes> System<B> {
    /// The file `name`. `None` when the system has none.
    pub fn read(&self, name: &str) -> io::Result<Option<Vec<u8>>> {
        for place in PLACES {
            let path: Vec<&str> = place.iter().copied().chain([name]).collect();
            if let Some(sum) = self.tree.find(&path)? {
                return self.image.0.file(&sum).map(Some);
            }
        }
        Ok(None)
    }
}

impl<B: Bytes> System<B> {
    /// Everything that it has, and who may do what with it ([`wim::Told::rights`]).
    pub fn all(&self) -> io::Result<(Vec<wim::Told>, Vec<Vec<u8>>)> {
        Ok((self.tree.all()?, self.tree.rights()?))
    }

    /// How long the file is that is known by `sum`.
    pub fn len_of(&self, sum: &wim::Sum) -> io::Result<u64> {
        self.image.0.len(sum)
    }

    /// Fills `into` with what that file has at `at` ([`wim::Installed::read_at`]).
    pub fn read_at(&self, sum: &wim::Sum, at: u64, into: &mut [u8]) -> io::Result<()> {
        self.image.0.read_at(sum, at, into)
    }
}

#[cfg(test)]
impl<B: Bytes> System<B> {
    /// The names of what is in the folder at `path`.
    pub fn names(&self, path: &[&str]) -> io::Result<Vec<String>> {
        let all = self.tree.list(path)?;
        Ok(all.into_iter().map(|(name, _)| name).collect())
    }

    /// Every file in the folder at `path`, by its name.
    pub fn all_in(&self, path: &[&str]) -> io::Result<Vec<(String, Vec<u8>)>> {
        let files = self.tree.list(path)?.into_iter();
        let files = files.filter_map(|(name, sum)| Some((name, sum?)));
        files
            .map(|(name, sum)| Ok((name, self.image.0.file(&sum)?)))
            .collect()
    }

    /// The file at `path`. `None` when there is none.
    pub fn at(&self, path: &[&str]) -> io::Result<Option<Vec<u8>>> {
        let found = self.tree.find(path)?;
        found.map(|sum| self.image.0.file(&sum)).transpose()
    }
}

impl<B: Bytes> System<B> {
    fn found(&self, bytes: Vec<u8>) -> Program {
        Program {
            bytes,
            is_checked: self.is_makers,
        }
    }
}

impl<B: Bytes> Files for System<B> {
    fn file(&self, name: &str) -> Option<Vec<u8>> {
        self.read(name).unwrap_or_else(|why| {
            eprintln!("reading {name} out of the image: {why}");
            None
        })
    }

    fn folder(&self, name: &str) -> &'static str {
        match self.tree.find(&["Windows", "System32", "drivers", name]) {
            Ok(Some(_)) => r"system32\drivers",
            _ => "system32",
        }
    }

    fn program(&self, name: &str) -> dsw_nt::Result<Option<Program>> {
        let read = self.read(name).map_err(|why| why.to_string())?;
        Ok(read.map(|bytes| self.found(bytes)))
    }

    fn driver(&self, path: &str) -> dsw_nt::Result<Option<Program>> {
        if !crate::folder::is_driver(path) {
            return Ok(None);
        }
        let path: Vec<&str> = ["Windows"].into_iter().chain(path.split('\\')).collect();
        let found = self.tree.find(&path);
        let read = found.and_then(|sum| sum.map(|sum| self.image.0.file(&sum)).transpose());
        let read = read.map_err(|why| why.to_string())?;
        Ok(read.map(|bytes| self.found(bytes)))
    }
}

#[cfg(test)]
pub mod made;

#[cfg(test)]
mod tests {
    use super::*;
    use dsw_nt::release;

    fn image() -> Vec<u8> {
        made::image(&[
            (
                "Core",
                vec![("Windows/System32/ntoskrnl.exe", b"home".to_vec())],
            ),
            (
                "Professional",
                vec![
                    ("Windows/System32/ntoskrnl.exe", made::long()),
                    ("Windows/System32/config/SYSTEM", b"settings".to_vec()),
                    (
                        "Windows/System32/config/SOFTWARE",
                        dsw_nt::made::software(&release::SUPPORTED[0]),
                    ),
                    ("Windows/System32/drivers/tm.sys", b"driver".to_vec()),
                    ("Windows/System32/none.txt", Vec::new()),
                ],
            ),
        ])
    }

    #[test]
    fn w_fr4_a_system_is_read_out_of_its_image() {
        let open = Image::of(image()).unwrap();
        let ids: Vec<_> = open.editions().iter().map(|one| &*one.id).collect();
        assert_eq!(ids, ["Core", "Professional"]);
        let system = open.system("professional").unwrap();
        assert_eq!(system.read("NTOSKRNL.exe").unwrap(), Some(made::long()));
        assert_eq!(system.file("system").unwrap(), b"settings");
        assert_eq!(system.file("tm.sys").unwrap(), b"driver");
        assert_eq!(system.release(), Ok(release::SUPPORTED[0]));
        assert_eq!(system.file("none.txt").unwrap(), b"");
        for name in ["config", "other.dll", "../tm.sys", ""] {
            assert_eq!(system.file(name), None, "{name}");
        }
        let why = Image::of(image()).unwrap().system("Server").err().unwrap();
        assert!(why.to_string().contains("Core, Professional"));
    }

    #[test]
    fn w_fr4_a_file_of_many_parts_is_whole_whoever_unpacked_them() {
        // More than one processor has something to do, and the last part is a short one.
        let mut long = made::long().repeat(100 * lzx::CHUNK / made::long().len() + 1);
        for (part, bytes) in long.chunks_mut(lzx::CHUNK).enumerate() {
            bytes[..2].copy_from_slice(&(part as u16).to_le_bytes());
        }
        long.truncate(100 * lzx::CHUNK + 5);
        let files = vec![("Windows/System32/long.dll", long.clone())];
        let image = Image::of(made::image(&[("Professional", files)])).unwrap();
        let system = image.system("Professional").unwrap();
        assert!(system.read("long.dll").unwrap() == Some(long));
    }

    #[test]
    fn w_fr4_any_stretch_of_a_file_is_read_out_of_an_image() {
        let mut long = made::long().repeat(5);
        // A part that cannot be made shorter: numbers of no order.
        let mut word = 1u32;
        for byte in &mut long[lzx::CHUNK..2 * lzx::CHUNK] {
            word = word.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            *byte = (word >> 24) as u8;
        }
        let files = vec![
            ("Windows/long", long.clone()),
            ("Windows/one", b"one".to_vec()),
        ];
        let image = Image::of(made::image(&[("Core", files)])).unwrap();
        let system = image.system("Core").unwrap();
        let (all, _) = system.all().unwrap();
        let sum = |name: &str| all.iter().find(|one| one.name == name).unwrap().sum;
        let (one, sum) = (sum("one"), sum("long"));
        assert_eq!(system.len_of(&sum).unwrap(), long.len() as u64);
        let part = lzx::CHUNK;
        for (at, len) in [
            (0, 1),
            (0, long.len()),
            (part - 1, 2),
            (part, part),
            (part + 7, 2 * part),
            (long.len() - 3, 3),
            (5, 0),
        ] {
            let mut into = vec![0; len];
            system.read_at(&sum, at as u64, &mut into).unwrap();
            assert!(into == long[at..at + len], "{len} bytes at {at}");
        }
        let mut into = [0; 2];
        system.read_at(&one, 1, &mut into).unwrap();
        assert_eq!(&into, b"ne");
        assert!(system.read_at(&one, 2, &mut into).is_err());
        assert!(system.read_at(&sum, u64::MAX, &mut into).is_err());
    }

    #[test]
    fn w_fr4_a_file_is_read_out_of_an_image_by_its_own_stretch_alone() {
        use std::cell::RefCell;
        use std::rc::Rc;

        struct Told(Vec<u8>, Rc<RefCell<Vec<usize>>>);
        impl Bytes for Told {
            fn read(&self, at: u64, into: &mut [u8]) -> io::Result<()> {
                self.1.borrow_mut().push(into.len());
                self.0.read(at, into)
            }
        }
        let asked = Rc::new(RefCell::new(Vec::new()));
        let bytes: Box<dyn Bytes> = Box::new(Told(image(), asked.clone()));
        let system = Image::of(bytes).unwrap().system("Professional").unwrap();
        asked.borrow_mut().clear();
        assert_eq!(system.read("tm.sys").unwrap().unwrap(), b"driver");
        assert_eq!(asked.borrow().len(), 1);
    }

    #[test]
    fn x_nfr7_an_image_that_is_cut_off_or_wrong_is_an_error() {
        let whole = image();
        let read = |image: Vec<u8>| -> io::Result<()> {
            let system = Image::of(image)?.system("Professional")?;
            for one in system.all()?.0.iter().filter(|one| !one.is_folder) {
                let len = system.len_of(&one.sum)?.min(100_000);
                system.read_at(&one.sum, 0, &mut vec![0; len as usize])?;
            }
            system.read("ntoskrnl.exe").map(drop)
        };
        assert!(read(whole.clone()).is_ok());
        for len in (0..whole.len()).step_by(1531) {
            let _ = read(whole[..len].to_vec());
        }
        // Everything but the empty beginning, where nothing is looked at.
        for at in (256 * 2048..whole.len()).step_by(28) {
            // What is empty is not read, and there is much of it.
            if whole[at..at + 4] == [0; 4] {
                continue;
            }
            let mut other = whole.clone();
            other[at..at + 4].fill(0xFF);
            let _ = read(other);
        }
    }
}
