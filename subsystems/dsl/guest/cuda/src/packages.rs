//! Which versions of NVIDIA's libraries this program came with, and having the host open the same.

use crate::calls::wire;
use crate::error;
use dsl_cuda_calls::{Package, COMING, GO_ON, LATER, LOOK, PACKAGES};
use std::collections::BTreeSet;
use std::ffi::CString;
use std::io::IsTerminal;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

/// The version of `package` among `names` of a folder, as `<package>-<version>.dist-info` says it, of
/// those that the host's files are for.
fn version_in(package: &Package, names: impl Iterator<Item = String>) -> Option<String> {
    let begins = package.name.replace('-', "_") + "-";
    let first = package.newest.split('.').next().unwrap_or_default();
    names
        .filter_map(|name| {
            let version = name.strip_prefix(&begins)?.strip_suffix(".dist-info")?;
            let plain = |byte: u8| byte.is_ascii_digit() || byte == b'.';
            (version.split('.').next() == Some(first) && version.bytes().all(plain))
                .then(|| version.to_owned())
        })
        .next()
}

/// The folders above the libraries in `maps`, a process's list of what it has in its memory.
fn folders(maps: &str) -> BTreeSet<&Path> {
    // A wheel's libraries are at most so deep in the folder that packages are in.
    const DEEP: usize = 5;
    let files = maps.lines().filter_map(|line| {
        let at = line.find('/')?;
        line[at..].contains(".so").then(|| Path::new(&line[at..]))
    });
    files
        .flat_map(|file| file.ancestors().skip(1).take(DEEP))
        .collect()
}

/// The version of `package` that was installed beside a library this program has loaded.
fn version(package: &Package) -> String {
    let maps = std::fs::read_to_string("/proc/self/maps").unwrap_or_default();
    let found = folders(&maps).into_iter().find_map(|folder| {
        let names = std::fs::read_dir(folder).ok()?.flatten();
        version_in(
            package,
            names.map(|entry| entry.file_name().to_string_lossy().into_owned()),
        )
    });
    found.unwrap_or_else(|| package.newest.to_owned())
}

/// The first numbers of [`version`], for a library that says its own.
pub fn version_of(which: u32) -> [u32; 3] {
    let version = PACKAGES.get(which as usize).map(version);
    let mut version = version.as_deref().unwrap_or_default().split('.');
    std::array::from_fn(|_| version.next().and_then(|one| one.parse().ok()).unwrap_or(0))
}

/// What the host says of a package, and with which word to the person.
fn ask(which: u32, version: &CString, step: u32) -> (i32, String) {
    let (mut said, mut size) = ([0u8; 1024], 0usize);
    // SAFETY: a text, room for as many bytes, and a word.
    let result = unsafe {
        wire::package(
            which,
            version.as_ptr().cast(),
            step,
            said.as_mut_ptr(),
            said.len(),
            (&raw mut size).cast(),
        )
    };
    let said = &said[..size.min(said.len())];
    (result, String::from_utf8_lossy(said).into_owned())
}

/// Tells the person how far a package is, on one line of a terminal. A file or a pipe hears of its
/// beginning and its end alone.
struct Progress {
    is_read: bool,
    told: bool,
}

impl Progress {
    fn at(&mut self, percent: &str) {
        if self.is_read {
            self.told = true;
            eprint!("\rDSL: {percent}%");
        }
    }
}

impl Drop for Progress {
    fn drop(&mut self) {
        if self.told {
            eprintln!();
        }
    }
}

/// Has the host open package `which`, once, and before it what that looks for: 0, or an error of the driver's kind. The person hears when
/// it has to be fetched first, and how far that is.
#[no_mangle]
pub extern "C" fn dsl_cuda_open(which: u32) -> i32 {
    /// `cudaErrorStartupFailure`.
    const FAILED: i32 = 127;
    const EACH: usize = PACKAGES.len();
    /// Those the host has open.
    static OPEN: [AtomicBool; EACH] = [const { AtomicBool::new(false) }; EACH];
    /// Why one could not be had. It was said, and would be no better a moment later.
    static FAILURES: [Mutex<Option<i32>>; EACH] = [const { Mutex::new(None) }; EACH];
    let place = which as usize;
    let (Some(package), Some(open)) = (PACKAGES.get(place), OPEN.get(place)) else {
        return error::INVALID_VALUE;
    };
    if open.load(Ordering::Acquire) {
        return 0;
    }
    for &needed in package.needs {
        match dsl_cuda_open(needed) {
            0 => {}
            error => return error,
        }
    }
    let mut failed = (FAILURES[place].lock()).unwrap_or_else(|held| held.into_inner());
    if open.load(Ordering::Acquire) {
        return 0;
    }
    if let Some(error) = *failed {
        return error;
    }
    let version = CString::new(version(package)).unwrap_or_default();
    let say = |line: &str| {
        if !line.is_empty() {
            dsl_cuda_link::say(line);
        }
    };
    let (mut result, mut said) = ask(which, &version, LOOK);
    if result == LATER {
        say(&said);
        let mut progress = Progress {
            is_read: std::io::stderr().is_terminal(),
            told: false,
        };
        (result, said) = ask(which, &version, GO_ON);
        while result == COMING {
            progress.at(&said);
            (result, said) = ask(which, &version, GO_ON);
        }
    }
    say(&said);
    match result {
        0 => open.store(true, Ordering::Release),
        // The driver's own errors, such as that there is no device, or that this process was copied.
        error if error > 0 => return error,
        _ => *failed = Some(FAILED),
    }
    failed.unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lfr8_a_library_is_of_the_version_that_was_installed_with_the_program() {
        let of = |package: &Package, names: &[&str]| {
            version_in(package, names.iter().map(|name| (*name).to_owned()))
        };
        let names = |names: &[&str]| of(&PACKAGES[0], names);
        let installed = [
            "torch",
            "nvidia",
            "nvidia_cuda_runtime_cu12-12.6.77.dist-info",
        ];
        assert_eq!(names(&installed), Some("12.6.77".to_owned()));
        assert_eq!(names(&["nvidia_cuda_runtime_cu12-..%2f.dist-info"]), None);
        let blas = ["nvidia_cublas_cu12-12.6.4.1.dist-info"];
        assert_eq!(names(&blas), None);
        assert_eq!(of(&PACKAGES[1], &blas), Some("12.6.4.1".to_owned()));
        assert_eq!(names(&["nvidia_cuda_runtime_cu12-13.0.1.dist-info"]), None);
    }

    #[test]
    fn lfr8_the_folder_of_a_programs_packages_is_found_by_its_libraries() {
        let maps = "7f00-7f01 r-xp 0 08:01 5 /home/a b/v/lib/python3.14/site-packages/torch/lib/libc10_cuda.so\n\
                    7f02-7f03 rw-p 0 00:00 0 [heap]\n\
                    7f04-7f05 r--p 0 08:01 6 /home/a b/data.txt\n";
        let folders = folders(maps);
        assert!(folders.contains(Path::new("/home/a b/v/lib/python3.14/site-packages")));
        assert!(!folders.contains(Path::new("/home/a b")));
    }
}
