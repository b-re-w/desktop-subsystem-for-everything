//! The files of an installed system, as they are in its folder of the system.

use std::path::{Path, PathBuf};

use dsw_nt::linked::{Files, Program};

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
    std::fs::read(place(system, places, name)?).ok()
}

/// Where that file is.
pub(crate) fn place(system: &Path, places: &[&str], name: &str) -> Option<PathBuf> {
    // A name out of a file is a name, and never a way elsewhere.
    if name.contains(['/', '\\', ':']) || name == ".." {
        return None;
    }
    places.iter().find_map(|place| {
        let folder = place
            .split('/')
            .try_fold(system.to_owned(), |folder, name| find(&folder, name))?;
        find(&folder, name).filter(|file| file.is_file())
    })
}

/// Which folder of `system` has the file `name`, as [`Files::folder`] says it.
pub(crate) fn has(system: &Path, name: &str) -> &'static str {
    match place_at(system, &format!(r"System32\drivers\{name}")) {
        Some(_) => r"system32\drivers",
        None => "system32",
    }
}

/// Where the file at `path` below `system` is, whose folders have a `\` between them.
fn place_at(system: &Path, path: &str) -> Option<PathBuf> {
    let mut names = path.split('\\');
    let is_name = |name: &str| !name.is_empty() && name != ".." && !name.contains(['/', ':']);
    let found = names.try_fold(system.to_owned(), |folder, name| {
        is_name(name).then(|| find(&folder, name))?
    });
    found.filter(|file| file.is_file())
}

/// Where the driver at `path` below `system` is. Drivers are in two folders, and nothing else is read there.
pub(crate) fn driver(system: &Path, path: &str) -> Option<PathBuf> {
    is_driver(path).then(|| place_at(system, path)).flatten()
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

    fn driver(&self, path: &str) -> dsw_nt::Result<Option<Program>> {
        let Some(file) = driver(&self.0, path) else {
            return Ok(None);
        };
        let bytes = std::fs::read(&file).map_err(|why| format!("reading it: {why}"))?;
        // Whoever names a folder says that it is a system's.
        Ok(Some(Program::unchecked(bytes)))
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
        assert_eq!(disk, Ok(Some(Program::unchecked(b"disk".to_vec()))));
        assert_eq!(files.folder("disk.sys"), r"system32\drivers");
        assert_eq!(files.folder("ntoskrnl.exe"), "system32");
        for path in [
            r"system32\config\SYSTEM",
            r"system32\drivers\..\config\SYSTEM",
            r"system32\drivers\..\..\other.sys",
            r"system32\drivers\none.sys",
        ] {
            assert_eq!(files.driver(path), Ok(None), "{path}");
        }
        std::fs::remove_dir_all(top).unwrap();
    }
}
