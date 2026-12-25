//! Copies of programs of an opened folder, with folders of the test's own in place of both.

use std::cell::RefCell;
use std::fs::{self, File, OpenOptions};
use std::io::Result;
use std::path::PathBuf;

use dsw_view::copies::{program, Disk};

struct Folders {
    folder: PathBuf,
    /// The copies that programs run from.
    running: RefCell<Vec<String>>,
}

impl Folders {
    fn new(name: &str) -> Folders {
        let folder = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(name);
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(folder.join("source")).unwrap();
        fs::create_dir_all(folder.join("copies")).unwrap();
        Folders {
            folder,
            running: RefCell::new(Vec::new()),
        }
    }

    fn at(&self, side: &str, path: &str) -> PathBuf {
        self.folder.join(side).join(path.replace(['\\', ':'], "_"))
    }

    fn write(&self, name: &str, text: &str) {
        fs::write(self.at("source", &format!(r"E:\Work\{name}")), text).unwrap();
    }

    fn read(&self, copy: &str) -> String {
        fs::read_to_string(self.at("copies", copy)).unwrap()
    }
}

impl Disk for Folders {
    fn source(&self, path: &str) -> Option<File> {
        File::open(self.at("source", path)).ok()
    }
    fn copy(&self, at: &str) -> Option<File> {
        File::open(self.at("copies", at)).ok()
    }
    fn make(&self, at: &str) -> Result<Option<File>> {
        if self.running.borrow().iter().any(|running| running == at) {
            return Ok(None);
        }
        let mut options = OpenOptions::new();
        options.write(true).create(true).truncate(true);
        options.open(self.at("copies", at)).map(Some)
    }
}

impl Drop for Folders {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.folder);
    }
}

#[test]
fn w_fr11_a_program_of_an_opened_folder_is_started_from_a_copy_that_is_the_same() {
    let folders = Folders::new("same");
    folders.write("app.exe", "one");
    folders.write("app.exe.manifest", "manifest");
    folders.write("data.bin", "data");
    let first = program(&folders, r"E:\Work\app.exe").unwrap();
    assert_eq!(first, r"0\E\Work\app.exe");
    assert_eq!(folders.read(&first), "one");
    assert_eq!(folders.read(r"0\E\Work\app.exe.manifest"), "manifest");
    // What the program reads later it reads where it is.
    assert!(folders.copy(r"0\E\Work\data.bin").is_none());

    // A second one of it runs from the same files.
    folders.running.borrow_mut().push(first.clone());
    assert_eq!(program(&folders, r"E:\Work\app.exe").unwrap(), first);

    // The app brought itself up to date while the old one runs.
    folders.write("app.exe", "newer");
    let second = program(&folders, r"E:\Work\app.exe").unwrap();
    assert_eq!(second, r"1\E\Work\app.exe");
    assert_eq!(folders.read(&second), "newer");
    assert_eq!(folders.read(&first), "one");
}

#[test]
fn w_fr11_a_file_the_app_removed_is_not_loaded_from_an_old_copy() {
    let folders = Folders::new("removed");
    folders.write("app.exe", "one");
    folders.write("app.exe.manifest", "manifest");
    program(&folders, r"E:\Work\app.exe").unwrap();
    fs::remove_file(folders.at("source", r"E:\Work\app.exe.manifest")).unwrap();
    let copy = program(&folders, r"E:\Work\app.exe").unwrap();
    assert_eq!(copy, r"1\E\Work\app.exe");
}

#[test]
fn w_fr11_a_program_that_is_not_there_has_no_copy() {
    let folders = Folders::new("missing");
    let why = program(&folders, r"E:\Work\app.exe").unwrap_err();
    assert_eq!(why.kind(), std::io::ErrorKind::NotFound);
}
