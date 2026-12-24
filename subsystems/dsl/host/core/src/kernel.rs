//! How DSL's one kernel process starts: the core's `dsx-process-kernel` with DSL's kernel and
//! every installed distribution given to it as a disk in a folder of the host.
//!
//! However many distributions are installed, there is one kernel process. DSL's first program
//! in the guest (`dsl-init`) mounts each distribution's disk and starts it in namespaces of its
//! own, with systemd as the first process there. A distribution has two disks: its publisher's
//! user space, which nobody writes and whose pages are the host's own cache of the file, and one
//! of the user's, which holds all that changed.

use std::path::{Path, PathBuf};

use crate::parts::Given;

/// The name the guest's log and the host's lists call DSL's guest.
pub const GUEST_NAME: &str = "DSL";

/// The container of the host that the kernel and every guest process run in. The kernel is not
/// started outside it: a host that cannot make it runs no guest.
pub const CONTAINER: &str = "dsl";

/// The prefixes of the names the kernel mounts a distribution's two folders by: the publisher's
/// user space and the user's data.
pub const SYSTEM_FOLDER: &str = "system-";
pub const DATA_FOLDER: &str = "data-";

/// The files of a distribution's two disks in their folders.
pub const SYSTEM_FILE: &str = "system.erofs";
pub const DATA_FILE: &str = "data.img";

/// What the name of the user's disk adds to the distribution's id: the disks are
/// `/dev/<id>` and `/dev/<id>-data`.
pub const DATA_DISK: &str = "-data";

/// The word that has the guest say what runs in each distribution once it is up.
pub const REPORT_WORD: &str = "dsl.report";

/// The kernel command line's word that names the installed distributions, in order.
pub const DISTRIBUTIONS_WORD: &str = "dsl.distros=";

/// A distribution on the host: its id and the folders its disks are in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Distribution {
    pub id: String,
    pub system: PathBuf,
    pub data: PathBuf,
}

/// What the kernel process is started with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plan {
    /// `dsx-process-kernel`.
    pub program: PathBuf,
    pub arguments: Vec<String>,
}

/// Why the kernel is not started.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NotStarted {
    /// No distribution is installed: there is nothing for the kernel to run.
    NoDistribution,
    /// The distributions and what they share do not fit in the kernel's command line.
    LineTooLong,
}

impl std::fmt::Display for NotStarted {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            NotStarted::NoDistribution => {
                "no distribution is installed; `dsl install <distribution>` adds one"
            }
            NotStarted::LineTooLong => {
                "more folders are shared with the distributions than the kernel can be told of"
            }
        })
    }
}

/// The room of the kernel's command line, with the zero after it.
const COMMAND_LINE: usize = 4096;

/// What starts DSL's kernel process.
#[derive(Debug, Clone)]
pub struct Start<'a> {
    /// `dsx-process-kernel`.
    pub program: &'a Path,
    /// DSL's kernel image.
    pub image: &'a Path,
    /// The archive of the guest's first files, which holds `dsl-init` as `/init`.
    pub first_files: &'a Path,
    /// The host's container the kernel runs in.
    pub container: &'a str,
    /// The memory the guest sees, in MiB, which is all the host has: a page is taken from the
    /// host only when the guest first uses it.
    pub memory_mb: u64,
    /// Whether the guest says on its console what it starts, for tests.
    pub report: bool,
    /// The installed distributions, in the order they were installed.
    pub distributions: &'a [Distribution],
    /// The programs of the host the guest reaches, by name and pipe, from DSL's parts
    /// ([`crate::parts`]).
    pub links: &'a [(String, String)],
    /// What the parts give it beside those.
    pub given: &'a Given,
}

/// The kernel process's arguments.
pub fn plan(start: &Start<'_>) -> Result<Plan, NotStarted> {
    if start.distributions.is_empty() {
        return Err(NotStarted::NoDistribution);
    }
    let mut arguments = vec![
        "--inside".to_owned(),
        start.container.to_owned(),
        "--memory".to_owned(),
        start.memory_mb.to_string(),
    ];
    arguments.extend(["--guest-name".to_owned(), GUEST_NAME.to_owned()]);
    // A distribution's servers are the user's own, who opens them at the host's localhost.
    arguments.push("--localhost".to_owned());
    arguments.extend([
        "--first-files".to_owned(),
        start.first_files.display().to_string(),
    ]);
    for distribution in start.distributions {
        for (prefix, folder) in [
            (SYSTEM_FOLDER, &distribution.system),
            (DATA_FOLDER, &distribution.data),
        ] {
            arguments.extend([
                "--folder".to_owned(),
                format!("{prefix}{}={}", distribution.id, folder.display()),
            ]);
        }
    }
    for (name, pipe) in start.links {
        arguments.extend(["--link".to_owned(), format!("{name}={pipe}")]);
    }
    for (name, folder) in &start.given.folders {
        arguments.extend([
            "--folder".to_owned(),
            format!("{name}={}", folder.display()),
        ]);
    }
    arguments.extend_from_slice(&start.given.arguments);
    // The end of the input is the power button: the kernel is asked to power off, and each
    // distribution's systemd stops its units.
    arguments.push("--power-button".to_owned());
    arguments.push(start.image.display().to_string());
    let ids: Vec<&str> = start.distributions.iter().map(|d| d.id.as_str()).collect();
    let mut line = vec![format!("{DISTRIBUTIONS_WORD}{}", ids.join(","))];
    for id in &ids {
        line.push(format!(
            "hosted_disk={id}={SYSTEM_FOLDER}{id}/{SYSTEM_FILE}"
        ));
        line.push(format!(
            "hosted_disk_writable={id}{DATA_DISK}={DATA_FOLDER}{id}/{DATA_FILE}"
        ));
    }
    line.extend_from_slice(&start.given.words);
    line.push(if start.report { REPORT_WORD } else { "quiet" }.to_owned());
    let line = line.join(" ");
    if line.len() >= COMMAND_LINE {
        return Err(NotStarted::LineTooLong);
    }
    arguments.push(line);
    Ok(Plan {
        program: start.program.to_owned(),
        arguments,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn distributions() -> Vec<Distribution> {
        vec![
            Distribution {
                id: "ubuntu-26.04".into(),
                system: "D:/dsl/ubuntu-26.04/system".into(),
                data: "D:/dsl/ubuntu-26.04/data".into(),
            },
            Distribution {
                id: "zorin-18-core".into(),
                system: "D:/dsl/zorin-18-core/system".into(),
                data: "D:/dsl/zorin-18-core/data".into(),
            },
        ]
    }

    #[test]
    fn x_fr7_a_distributions_servers_are_reached_at_the_hosts_localhost() {
        let plan = plan(&Start {
            program: Path::new("dsx-process-kernel"),
            image: Path::new("dsl-kernel"),
            first_files: Path::new("dsl-first-files.cpio"),
            container: CONTAINER,
            memory_mb: 1024,
            report: false,
            distributions: &distributions(),
            links: &[],
            given: &Given::default(),
        })
        .unwrap();
        // It is an option of the program's, so it comes before the kernel's image.
        let place = |word: &str| plan.arguments.iter().position(|given| given == word);
        assert!(place("--localhost").unwrap() < place("dsl-kernel").unwrap());
    }

    #[test]
    fn l_fr1_two_distributions_run_on_one_kernel_process() {
        let distributions = distributions();
        let links = [("dsl-example".to_owned(), r"\\.\pipe\dsl-example".to_owned())];
        let given = Given {
            folders: vec![("share-1".into(), "D:/work".into())],
            arguments: vec![
                "--sound-name".into(),
                "DSL".into(),
                "--system-folder".into(),
                "nvidia-0=/usr/lib64".into(),
                "--device".into(),
                "/dev/nvidiactl".into(),
            ],
            words: vec![
                "dsl.share=ubuntu-26.04:share-1:work".into(),
                "dsl.nvidia=580.95.05:1".into(),
            ],
        };
        let start = Start {
            program: Path::new("dsx-process-kernel.exe"),
            image: Path::new("dsl-kernel"),
            first_files: Path::new("dsl-first-files.cpio"),
            container: "dsl",
            memory_mb: 65536,
            report: false,
            distributions: &distributions,
            links: &links,
            given: &given,
        };
        let plan = plan(&start).unwrap();
        let folders: Vec<_> = plan
            .arguments
            .windows(2)
            .filter(|pair| pair[0] == "--folder")
            .map(|pair| pair[1].clone())
            .collect();
        assert_eq!(
            folders,
            [
                "system-ubuntu-26.04=D:/dsl/ubuntu-26.04/system",
                "data-ubuntu-26.04=D:/dsl/ubuntu-26.04/data",
                "system-zorin-18-core=D:/dsl/zorin-18-core/system",
                "data-zorin-18-core=D:/dsl/zorin-18-core/data",
                "share-1=D:/work"
            ]
        );
        assert!(plan
            .arguments
            .contains(&r"dsl-example=\\.\pipe\dsl-example".to_owned()));
        assert_eq!(
            plan.arguments.last().unwrap(),
            "dsl.distros=ubuntu-26.04,zorin-18-core \
             hosted_disk=ubuntu-26.04=system-ubuntu-26.04/system.erofs \
             hosted_disk_writable=ubuntu-26.04-data=data-ubuntu-26.04/data.img \
             hosted_disk=zorin-18-core=system-zorin-18-core/system.erofs \
             hosted_disk_writable=zorin-18-core-data=data-zorin-18-core/data.img \
             dsl.share=ubuntu-26.04:share-1:work dsl.nvidia=580.95.05:1 quiet"
        );
        let given: Vec<_> = plan
            .arguments
            .windows(2)
            .filter(|pair| ["--system-folder", "--device"].contains(&pair[0].as_str()))
            .map(|pair| pair[1].as_str())
            .collect();
        assert_eq!(given, ["nvidia-0=/usr/lib64", "/dev/nvidiactl"]);
        // The guest has all of the host's memory to use, and always runs in the container.
        assert_eq!(
            plan.arguments[..4],
            ["--inside", "dsl", "--memory", "65536"]
        );
    }

    #[test]
    fn no_distribution_starts_no_kernel() {
        let start = Start {
            program: Path::new("k"),
            image: Path::new("i"),
            first_files: Path::new("f"),
            container: "dsl",
            memory_mb: 65536,
            report: false,
            distributions: &[],
            links: &[],
            given: &Given::default(),
        };
        assert_eq!(plan(&start), Err(NotStarted::NoDistribution));
    }
}
