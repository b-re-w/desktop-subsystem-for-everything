//! The files of an installed system, as they are in its folder of the system.

use std::path::{Path, PathBuf};

use dsw_nt::linked::Files;

/// The system's folder, in which `System32` is.
pub struct Installed(pub PathBuf);

/// Where a start looks: the libraries, the drivers, the settings, and the lists of faults of computers and drivers.
const PLACES: [&str; 5] = [
    "System32",
    "System32/drivers",
    "System32/config",
    "INF",
    "apppatch",
];

/// What is called `name` in `folder`, however the case of its letters is: the system's own file system
/// takes any, and the one of this host may not.
fn find(folder: &Path, name: &str) -> Option<PathBuf> {
    let exact = folder.join(name);
    if exact.exists() {
        return Some(exact);
    }
    let entries = std::fs::read_dir(folder).ok()?;
    let mut names = entries.flatten().map(|entry| entry.file_name());
    let found = names.find(|found| found.to_string_lossy().eq_ignore_ascii_case(name))?;
    Some(folder.join(found))
}

/// The file `name` of the first of `places` in `system` that has it. It is opened to be read alone, and
/// whoever uses it goes on using it.
pub(crate) fn read(system: &Path, places: &[&str], name: &str) -> Option<Vec<u8>> {
    // A name out of a file is a name, and never a way elsewhere.
    if name.contains(['/', '\\', ':']) || name == ".." {
        return None;
    }
    places.iter().find_map(|place| {
        let folder = place
            .split('/')
            .try_fold(system.to_owned(), |folder, name| find(&folder, name))?;
        let file = find(&folder, name).filter(|file| file.is_file())?;
        std::fs::read(file).ok()
    })
}

/// Which folder of `system` has the file `name`, as [`Files::folder`] says it.
pub(crate) fn has(system: &Path, name: &str) -> &'static str {
    match read_at(system, &format!(r"System32\drivers\{name}"), |file| {
        file.is_file()
    }) {
        true => r"system32\drivers",
        false => "system32",
    }
}

/// What `then` makes of the file at `path` below `system`, whose folders have a `\` between them.
fn read_at<T: Default>(system: &Path, path: &str, then: impl Fn(&Path) -> T) -> T {
    let mut names = path.split('\\');
    let is_name = |name: &str| !name.is_empty() && name != ".." && !name.contains(['/', ':']);
    let found = names.try_fold(system.to_owned(), |folder, name| {
        is_name(name).then(|| find(&folder, name))?
    });
    found.map(|file| then(&file)).unwrap_or_default()
}

/// The driver at `path` below `system`. Drivers are in two folders, and nothing else is read there.
pub(crate) fn driver(system: &Path, path: &str) -> Option<Vec<u8>> {
    is_driver(path)
        .then(|| read_at(system, path, |file| std::fs::read(file).ok()))
        .flatten()
}

/// Whether `path` is one that a driver of the system may have.
pub(crate) fn is_driver(path: &str) -> bool {
    let path = path.to_ascii_lowercase();
    let mut places = [r"system32\drivers\", r"system32\driverstore\"].iter();
    places.any(|place| path.starts_with(place)) && path.ends_with(".sys")
}

impl Files for Installed {
    fn file(&self, name: &str) -> Option<Vec<u8>> {
        read(&self.0, &PLACES, name)
    }

    fn folder(&self, name: &str) -> &'static str {
        has(&self.0, name)
    }

    fn driver(&self, path: &str) -> Option<Vec<u8>> {
        driver(&self.0, path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn w_fr1_a_file_of_the_system_is_found_by_its_name_alone() {
        let top = std::env::temp_dir().join(format!("dsw-files-{}", std::process::id()));
        std::fs::create_dir_all(top.join("system32/Config")).unwrap();
        std::fs::write(top.join("system32/NTOSKRNL.EXE"), "kernel").unwrap();
        std::fs::write(top.join("system32/Config/SYSTEM"), "settings").unwrap();
        std::fs::write(top.join("other"), "other").unwrap();
        let files = Installed(top.clone());
        assert_eq!(files.file("ntoskrnl.exe").unwrap(), b"kernel");
        assert_eq!(files.file("system").unwrap(), b"settings");
        for name in ["other", "../other", r"..\other", "config", "none.dll"] {
            assert_eq!(files.file(name), None, "{name}");
        }
        std::fs::create_dir_all(top.join("system32/drivers")).unwrap();
        std::fs::write(top.join("system32/drivers/Disk.sys"), "disk").unwrap();
        let disk = files.driver(r"System32\Drivers\disk.sys");
        assert_eq!(disk.unwrap(), b"disk");
        assert_eq!(files.folder("disk.sys"), r"system32\drivers");
        assert_eq!(files.folder("ntoskrnl.exe"), "system32");
        for path in [
            r"system32\config\SYSTEM",
            r"system32\drivers\..\config\SYSTEM",
            r"system32\drivers\..\..\other.sys",
            r"system32\drivers\none.sys",
        ] {
            assert_eq!(files.driver(path), None, "{path}");
        }
        std::fs::remove_dir_all(top).unwrap();
    }
}
