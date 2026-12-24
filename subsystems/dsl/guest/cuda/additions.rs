//! What a distribution gets so that its programs find CUDA and NVML, where the host has them.
//!
//! On a Windows host DSL's own libraries (`src/`, `nvml/`) talk to the host's driver through
//! `/dev/host-cuda`, from a folder of the host that DSL shows only where the driver is, and
//! `nvidia-smi` is the one the driver installed for Linux on the host. On a
//! Linux host the driver's own library talks to the nodes of the host's driver, from the folders
//! of the host it is in. Without either nothing is added, and a program finds no library, as on a
//! computer without a GPU of NVIDIA's.
//!
//! The files stay where they are: a distribution has links to them, in memory. This file is part
//! of `dsl-init`, which mounts the host's folders once for every distribution.

use crate::driver;
use crate::units::Addition;
use std::path::{Path, PathBuf};

/// Where the part's files are for `dsl-init`, and for a distribution.
const HERE: &str = "/dsl/cuda";
const THERE: &str = "/run/dsl/parts/cuda";
/// Who answers DSL's own libraries.
const SERVICE: &str = "/dev/host-cuda";
/// The nodes of the host's driver, by the one every program opens.
const NODES: &str = "/dev/nvidiactl";

/// The name of the folder a distribution has its processor's libraries in.
const TRIPLET: &str = if cfg!(target_arch = "aarch64") {
    "aarch64-linux-gnu"
} else {
    "x86_64-linux-gnu"
};

/// The links of every distribution.
pub fn additions() -> Vec<Addition> {
    let line = std::fs::read_to_string("/proc/cmdline").unwrap_or_default();
    let mut links = Vec::new();
    if Path::new(SERVICE).exists() {
        open_to_all(SERVICE);
        if mounted(driver::OWN_FOLDER) {
            links.extend(own(TRIPLET));
        }
        if driver::has_tools(&line) && mounted(driver::TOOLS) {
            let target = format!("{THERE}/{}/{}", driver::TOOLS, driver::MANAGER);
            links.push((format!("/usr/bin/{}", driver::MANAGER), target));
        }
    } else if Path::new(NODES).exists() {
        if let Some((version, count)) = driver::told(&line) {
            let names = (0..count).map(|at| format!("{}{at}", driver::FOLDER));
            let folders: Vec<PathBuf> = names
                .filter(|name| mounted(name))
                .map(|name| Path::new(HERE).join(name))
                .collect();
            links.extend(theirs(&version, &folders, TRIPLET));
        }
    }
    links
        .into_iter()
        .map(|(path, target)| Addition::Link { path, target })
        .collect()
}

/// The links to DSL's own libraries.
fn own(triplet: &str) -> Vec<(String, String)> {
    let [cuda, management] = driver::OWN;
    // The plain name, which some programs load, is the same library.
    [(cuda, cuda), ("libcuda.so", cuda), (management, management)]
        .into_iter()
        .map(|(name, file)| {
            (
                format!("/usr/lib/{triplet}/{name}"),
                format!("{THERE}/{}/{file}", driver::OWN_FOLDER),
            )
        })
        .collect()
}

/// The links to the files of the host's driver, which `dsl-init` has below [`HERE`].
fn theirs(version: &str, folders: &[PathBuf], triplet: &str) -> Vec<(String, String)> {
    driver::links(version, folders, triplet)
        .into_iter()
        .map(|(path, file)| {
            let file = file.strip_prefix(HERE).unwrap_or(&file).to_owned();
            (path, format!("{THERE}/{}", file.display()))
        })
        .collect()
}

/// Whether the host's folder that the kernel has by `name` is at its place below [`HERE`], which
/// every distribution sees. It is mounted when it is first asked for.
#[cfg(target_os = "linux")]
fn mounted(name: &str) -> bool {
    let place = Path::new(HERE).join(name);
    if place.is_dir() {
        return true;
    }
    let fixed = libc::MS_RDONLY | libc::MS_NOSUID | libc::MS_NODEV;
    match crate::sys::mount(name, &place, "hosted", fixed, "") {
        Ok(()) => true,
        Err(why) => {
            eprintln!("dsl-init: the host's folder {name} is not there: {why}");
            let _ = std::fs::remove_dir(&place);
            false
        }
    }
}

#[cfg(not(target_os = "linux"))]
fn mounted(_name: &str) -> bool {
    false
}

/// Any user of a distribution may use the GPU, as with the nodes of NVIDIA's driver. Each
/// distribution's node is made with the access this one has.
#[cfg(target_os = "linux")]
fn open_to_all(node: &str) {
    use std::os::unix::fs::PermissionsExt;
    if let Err(why) = std::fs::set_permissions(node, std::fs::Permissions::from_mode(0o666)) {
        eprintln!("dsl-init: only root may use {node}: {why}");
    }
}

#[cfg(not(target_os = "linux"))]
fn open_to_all(_node: &str) {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lfr8_without_a_driver_on_the_host_no_library_is_there() {
        assert_eq!(additions(), []);
    }

    #[test]
    fn lfr8_programs_find_the_guests_own_library_where_they_look() {
        let links = own("x86_64-linux-gnu");
        assert!(links.contains(&(
            "/usr/lib/x86_64-linux-gnu/libcuda.so".into(),
            "/run/dsl/parts/cuda/cuda-libraries/libcuda.so.1".into()
        )));
        assert_eq!(links.len(), 3);
    }
}
