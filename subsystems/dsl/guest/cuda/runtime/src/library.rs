//! Which version of the runtime this program came with, and having the host open the same.

use crate::{driver, wire};
use dsl_cuda_calls::LATER;
use std::collections::BTreeSet;
use std::ffi::CString;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

/// The version for a program that says none: the last one that works as every 12 before it.
const NEWEST: &str = "12.9.79";
/// How NVIDIA's packages of it begin.
const PACKAGE: &str = "nvidia_cuda_runtime_cu12-";

/// The host has it open.
static OPEN: AtomicBool = AtomicBool::new(false);

/// The version among `names` of a folder, as `<package>-<version>.dist-info` says it.
fn version_in(names: impl Iterator<Item = String>) -> Option<String> {
    names
        .filter_map(|name| {
            let version = name.strip_prefix(PACKAGE)?.strip_suffix(".dist-info")?;
            let plain = |byte: u8| byte.is_ascii_digit() || byte == b'.';
            (version.starts_with("12.") && version.bytes().all(plain)).then(|| version.to_owned())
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

/// The version of the runtime that was installed beside a library this program has loaded.
fn version() -> String {
    let maps = std::fs::read_to_string("/proc/self/maps").unwrap_or_default();
    let found = folders(&maps).into_iter().find_map(|folder| {
        let names = std::fs::read_dir(folder).ok()?.flatten();
        version_in(names.map(|entry| entry.file_name().to_string_lossy().into_owned()))
    });
    found.unwrap_or_else(|| NEWEST.to_owned())
}

fn ask(version: &CString, fetch: bool) -> (i32, CString) {
    let (mut said, mut size) = ([0u8; 1024], 0usize);
    // SAFETY: a text, room for as many bytes, and a word.
    let result = unsafe {
        wire::library(
            version.as_ptr().cast(),
            u32::from(fetch),
            said.as_mut_ptr(),
            said.len(),
            (&raw mut size).cast(),
        )
    };
    let said = CString::new(&said[..size.min(said.len())]).unwrap_or_default();
    (result, said)
}

/// Has the host open the runtime, once. The person hears when it has to be fetched first.
pub fn open() -> Result<(), i32> {
    /// `cudaErrorStartupFailure`.
    const FAILED: i32 = 127;
    static ONE: Mutex<Option<i32>> = Mutex::new(None);
    if OPEN.load(Ordering::Acquire) {
        return Ok(());
    }
    let mut failed = ONE.lock().unwrap_or_else(|held| held.into_inner());
    if OPEN.load(Ordering::Acquire) {
        return Ok(());
    }
    // It was said why, and would be no better a moment later.
    if let Some(error) = *failed {
        return Err(error);
    }
    let version = CString::new(version()).unwrap_or_default();
    let say = |line: &CString| {
        if !line.is_empty() {
            // SAFETY: a text.
            unsafe { driver::dsl_cuda_say(line.as_ptr()) };
        }
    };
    let (mut result, mut said) = ask(&version, false);
    if result == LATER {
        say(&said);
        (result, said) = ask(&version, true);
    }
    say(&said);
    match result {
        0 => {
            OPEN.store(true, Ordering::Release);
            Ok(())
        }
        // The driver's own errors, such as that there is no device, or that this process was copied.
        error if error > 0 => Err(error),
        _ => {
            *failed = Some(FAILED);
            Err(FAILED)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lfr8_the_runtime_is_the_version_that_was_installed_with_the_program() {
        let names = |names: &[&str]| version_in(names.iter().map(|name| (*name).to_owned()));
        let installed = [
            "torch",
            "nvidia",
            "nvidia_cuda_runtime_cu12-12.6.77.dist-info",
        ];
        assert_eq!(names(&installed), Some("12.6.77".to_owned()));
        assert_eq!(names(&["nvidia_cuda_runtime_cu12-..%2f.dist-info"]), None);
        assert_eq!(names(&["nvidia_cublas_cu12-12.6.4.1.dist-info"]), None);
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
