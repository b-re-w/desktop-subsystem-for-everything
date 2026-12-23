//! CUDA joins the service here (`subsystems/dsl/host/cuda/` has the whole of it).
//!
//! On Windows the guest's own libraries reach the host's driver through a service that listens as
//! `/dev/host-cuda`. On Linux the guest has the nodes of the host's driver and the driver's own
//! library, from the folders of the host it is in. Without a driver, and on every other host, the
//! part adds nothing, and the guest has no such library.
//!
//! The guest's own libraries stay files of the Windows host, beside this program, and the guest is
//! shown their folder only where the driver is: another host has nothing of them in its memory.

use crate::parts::Part;
use dsl_host_cuda::driver;
use std::path::PathBuf;

/// The part, with what it found on this host when it was made.
pub struct Cuda {
    #[cfg(windows)]
    service: Option<dsl_host_cuda::service::Service>,
    folders: Vec<(String, PathBuf)>,
    nodes: Vec<PathBuf>,
    words: Vec<String>,
}

impl Cuda {
    #[cfg(windows)]
    pub fn new() -> Self {
        use dsl_host_cuda::service::{has_driver, system_folder, Service};
        let mut part = Self {
            service: None,
            folders: Vec::new(),
            nodes: Vec::new(),
            words: Vec::new(),
        };
        if !has_driver() {
            return part;
        }
        let libraries = std::env::current_exe()
            .map(|own| own.with_file_name("cuda"))
            .unwrap_or_default();
        if let Some(missing) = (driver::OWN.iter()).find(|name| !libraries.join(name).is_file()) {
            eprintln!(
                "dsl-hostd: programs of the guest have no CUDA: {} is not there",
                libraries.join(missing).display()
            );
            return part;
        }
        let started = std::env::current_exe().and_then(|own| {
            let worker = own.with_file_name(format!("dsl-cuda{}", std::env::consts::EXE_SUFFIX));
            Service::start(crate::kernel::CONTAINER, &worker)
        });
        match started {
            Ok(service) => {
                part.service = Some(service);
                part.folders
                    .push((driver::OWN_FOLDER.to_owned(), libraries));
            }
            Err(why) => {
                eprintln!("dsl-hostd: programs of the guest have no CUDA: {why}");
                return part;
            }
        }
        // The driver installs its own `nvidia-smi` for Linux with the host's, and the guest runs
        // it from there.
        let folder = system_folder().map(|system| system.join(r"lxss\lib"));
        if let Some(folder) = folder.filter(|folder| folder.join(driver::MANAGER).is_file()) {
            part.folders.push((driver::TOOLS.to_owned(), folder));
            part.words.push(driver::TOOLS_WORD.to_owned());
        }
        part
    }

    #[cfg(target_os = "linux")]
    pub fn new() -> Self {
        let root = std::path::Path::new("/");
        let nodes = driver::nodes(root);
        match driver::find(root).filter(|_| !nodes.is_empty()) {
            Some(found) => Self {
                folders: found.named(),
                nodes,
                words: vec![found.word()],
            },
            None => Self {
                folders: Vec::new(),
                nodes: Vec::new(),
                words: Vec::new(),
            },
        }
    }
}

impl Default for Cuda {
    fn default() -> Self {
        Self::new()
    }
}

impl Part for Cuda {
    fn name(&self) -> &'static str {
        "cuda"
    }

    #[cfg(windows)]
    fn links(&self) -> Vec<(String, String)> {
        let service = self.service.iter();
        service
            .map(|service| {
                let name = dsl_host_cuda::service::LINK.to_owned();
                (name, service.place().to_owned())
            })
            .collect()
    }

    fn folders(&self) -> Vec<(String, PathBuf)> {
        self.folders.clone()
    }

    fn nodes(&self) -> Vec<PathBuf> {
        self.nodes.clone()
    }

    fn words(&self) -> Vec<String> {
        self.words.clone()
    }
}
