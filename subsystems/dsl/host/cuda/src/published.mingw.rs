//! NVIDIA's libraries of CUDA for Windows, which no driver brings: where they are on this computer,
//! and getting them there.
//!
//! None of them comes with this subsystem. Someone who installed the CUDA Toolkit has them. For
//! everybody else NVIDIA publishes the same packages for Windows that a program's Linux packages
//! are, under the same version, and the computer of the person fetches them once from there, when
//! a program first needs them. NVIDIA's terms lie beside them, as they are in the package.

use dsx_api::web::{Policy, Web};
use sha2::{Digest, Sha256};
use std::fs;
use std::io::{self, Read};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;

/// The names of a package, and of the file in it that is opened.
pub struct Package {
    pub name: &'static str,
    /// What it is to the person.
    pub what: &'static str,
    pub file: &'static str,
}

pub const RUNTIME: Package = Package {
    name: "nvidia-cuda-runtime-cu12",
    what: "CUDA runtime",
    file: "cudart64_12.dll",
};

/// Where NVIDIA has its terms, which are in each package too.
const TERMS: &str = "https://docs.nvidia.com/cuda/eula/";
const LICENSE: &str = "License.txt";

/// A package's file, as the place where it is published says.
struct Published {
    url: String,
    size: u64,
    sha256: String,
}

/// Whether `version` is one, and so also a folder's name and no way out of one.
fn is_version(version: &str) -> bool {
    let plain = |part: &str| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit());
    version.split('.').count() >= 2 && version.split('.').all(plain)
}

/// Where the CUDA Toolkit of `version` has its libraries, by its first two numbers.
fn of_toolkit(programs: &Path, version: &str) -> PathBuf {
    let numbers: Vec<_> = version.split('.').take(2).collect();
    programs
        .join(r"NVIDIA GPU Computing Toolkit\CUDA")
        .join(format!("v{}", numbers.join(".")))
        .join("bin")
}

fn folder(store: &Path, package: &Package, version: &str) -> PathBuf {
    store.join(package.name).join(version)
}

/// The package's file on this computer.
pub fn find(store: &Path, package: &Package, version: &str) -> Option<PathBuf> {
    if !is_version(version) {
        return None;
    }
    let programs = std::env::var_os("ProgramFiles").map(PathBuf::from);
    let toolkit = programs.map(|programs| of_toolkit(&programs, version));
    let places = toolkit.into_iter().chain([folder(store, package, version)]);
    places
        .map(|place| place.join(package.file))
        .find(|file| file.is_file())
}

/// What `json`, PyPI's word on a version of a package, says of its file for this Windows.
fn published(json: &[u8]) -> Option<Published> {
    let about: serde_json::Value = serde_json::from_slice(json).ok()?;
    about["urls"].as_array()?.iter().find_map(|file| {
        let url = file["url"].as_str()?;
        let ours = file["filename"].as_str()?.ends_with("-win_amd64.whl")
            && url.starts_with("https://files.pythonhosted.org/");
        ours.then_some(())?;
        Some(Published {
            url: url.to_owned(),
            size: file["size"].as_u64()?,
            sha256: file["digests"]["sha256"].as_str()?.to_owned(),
        })
    })
}

fn web() -> Web {
    Web::new(format!("DSL/{}", env!("CARGO_PKG_VERSION")))
}

fn look_up(package: &Package, version: &str) -> Result<Published, String> {
    if !is_version(version) {
        return Err(format!("{version} is no version"));
    }
    let url = format!("https://pypi.org/pypi/{}/{version}/json", package.name);
    let mut json = Vec::new();
    web().get(&url, &Policy::document(4 << 20), &mut json)?;
    published(&json).ok_or_else(|| {
        format!(
            "NVIDIA has published no {} {version} for Windows",
            package.name
        )
    })
}

/// Megabytes, as a person reads them.
fn size(bytes: u64) -> String {
    let tenths = bytes.div_ceil(100_000).max(1);
    format!("{}.{} MB", tenths / 10, tenths % 10)
}

/// What the person hears before a package is fetched.
pub fn offer(store: &Path, package: &Package, version: &str) -> Result<String, String> {
    let file = look_up(package, version)?;
    Ok(format!(
        "this program needs NVIDIA's {} {version}. NVIDIA's own for Windows, {}, is fetched once \
         from PyPI, where NVIDIA publishes it, to {}. NVIDIA's terms apply to it: {TERMS}",
        package.what,
        size(file.size),
        folder(store, package, version).display(),
    ))
}

fn sum(file: &Path) -> io::Result<String> {
    let (mut file, mut sum) = (fs::File::open(file)?, Sha256::new());
    let mut some = vec![0; 1 << 20];
    loop {
        match file.read(&mut some)? {
            0 => break,
            count => sum.update(&some[..count]),
        }
    }
    let sum = sum.finalize();
    Ok(sum.iter().map(|byte| format!("{byte:02x}")).collect())
}

/// Fetches a package, and gives its file.
pub fn fetch(store: &Path, package: &Package, version: &str) -> Result<PathBuf, String> {
    let file = look_up(package, version)?;
    let to = folder(store, package, version);
    // Two programs may do this at once: each has its own, and one of them is the first.
    let work = store.join(format!("coming-{}", std::process::id()));
    let done = (|| {
        fs::create_dir_all(&work).map_err(|why| format!("{}: {why}", work.display()))?;
        let wheel = work.join("package.whl");
        web().resume(&file.url, &wheel, file.size, &mut |_| ())?;
        let has = sum(&wheel).map_err(|why| format!("{}: {why}", wheel.display()))?;
        if has != file.sha256 {
            return Err("what came is not what NVIDIA published".to_owned());
        }
        let made = work.join(version);
        unpack(&wheel, &made)?;
        if !made.join(package.file).is_file() {
            return Err(format!("the package has no {}", package.file));
        }
        let parent = store.join(package.name);
        fs::create_dir_all(&parent).map_err(|why| format!("{}: {why}", parent.display()))?;
        match fs::rename(&made, &to) {
            Err(why) if !to.join(package.file).is_file() => Err(format!("{}: {why}", to.display())),
            _ => Ok(to.join(package.file)),
        }
    })();
    let _ = fs::remove_dir_all(&work);
    done.map_err(|why| format!("NVIDIA's {} {version} did not come: {why}", package.what))
}

/// Takes the libraries and the terms out of a package, all into one folder, by the host's own
/// program for archives.
fn unpack(wheel: &Path, to: &Path) -> Result<(), String> {
    let system = crate::service::system_folder().ok_or("this computer has no system folder")?;
    let flat = to.join("whole");
    fs::create_dir_all(&flat).map_err(|why| format!("{}: {why}", flat.display()))?;
    let ended = Command::new(system.join("tar.exe"))
        .arg("-xf")
        .arg(wheel)
        .arg("-C")
        .arg(&flat)
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|why| format!("tar.exe: {why}"))?;
    if !ended.status.success() {
        let why = String::from_utf8_lossy(&ended.stderr);
        return Err(format!("tar.exe: {}", why.trim()));
    }
    let mut folders = vec![flat.clone()];
    while let Some(folder) = folders.pop() {
        let entries = fs::read_dir(&folder).map_err(|why| why.to_string())?;
        for entry in entries.flatten() {
            let (path, name) = (entry.path(), entry.file_name());
            if path.is_dir() {
                folders.push(path);
            } else if path.extension().is_some_and(|end| end == "dll") || name == LICENSE {
                fs::rename(&path, to.join(&name)).map_err(|why| why.to_string())?;
            }
        }
    }
    fs::remove_dir_all(&flat).map_err(|why| why.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lfr8_only_nvidias_package_for_windows_of_the_same_version_is_taken() {
        let json = br#"{"urls": [
            {"filename": "n-12.6.77-py3-none-manylinux2014_x86_64.whl", "size": 5,
             "url": "https://files.pythonhosted.org/a", "digests": {"sha256": "00"}},
            {"filename": "n-12.6.77-py3-none-win_amd64.whl", "size": 7,
             "url": "https://files.pythonhosted.org/b", "digests": {"sha256": "ab"}}]}"#;
        let file = published(json).unwrap();
        assert_eq!(
            (file.url.as_str(), file.size),
            ("https://files.pythonhosted.org/b", 7)
        );
        assert_eq!(file.sha256, "ab");
        let elsewhere = String::from_utf8_lossy(json).replace("files.pythonhosted.org", "x.org");
        assert!(published(elsewhere.as_bytes()).is_none());
        for version in ["", "12", "12..6", "../12.6", "12.6.77/..", "12.6a"] {
            assert!(!is_version(version), "{version}");
            assert!(find(Path::new("none"), &RUNTIME, version).is_none());
        }
    }

    #[test]
    fn lfr8_a_library_that_is_there_is_not_fetched_again() {
        let store = std::env::temp_dir().join(format!("dsl-published-{}", std::process::id()));
        // A version no toolkit has.
        let version = "12.99.1";
        assert_eq!(find(&store, &RUNTIME, version), None);
        let place = folder(&store, &RUNTIME, version);
        fs::create_dir_all(&place).unwrap();
        fs::write(place.join(RUNTIME.file), "").unwrap();
        assert_eq!(
            find(&store, &RUNTIME, version),
            Some(place.join(RUNTIME.file))
        );
        fs::remove_dir_all(store).unwrap();
        let toolkit = of_toolkit(Path::new("p"), "12.6.77");
        assert!(toolkit.ends_with(r"CUDA\v12.6\bin"));
    }

    #[test]
    fn lfr8_a_size_is_said_as_a_person_reads_it() {
        assert_eq!(size(1), "0.1 MB");
        assert_eq!(size(414_000_000), "414.0 MB");
    }
}
