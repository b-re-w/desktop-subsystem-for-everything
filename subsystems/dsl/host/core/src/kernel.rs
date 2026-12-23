//! How DSL's one kernel process starts: the core's `dsx-process-kernel` with DSL's kernel and
//! every installed distribution given to it as a disk in a folder of the host.
//!
//! However many distributions are installed, there is one kernel process. DSL's first program
//! in the guest (`dsl-init`) mounts each distribution's disk and starts it in namespaces of its
//! own, with systemd as the first process there. A distribution's disk is an ext4 of its
//! publisher's user space, unchanged (`distros/fetch.sh`); the guest writes it like any disk,
//! and what it discards takes no room on the host. The host's drives are folders of the host,
//! which a distribution sees under `/mnt/<letter>` without a virtual file system between.

use std::path::{Path, PathBuf};

/// The name the guest's log and the host's lists call DSL's guest.
pub const GUEST_NAME: &str = "DSL";

/// The prefix of the name the kernel mounts a distribution's folder by.
pub const DISTRIBUTION_FOLDER: &str = "distro-";

/// The file of a distribution's disk in its folder.
pub const DISK_FILE: &str = "root.ext4";

/// The prefix of the name the kernel mounts a drive of the host by.
pub const DRIVE_FOLDER: &str = "drive-";

/// The kernel command line's word that names the installed distributions, in order.
pub const DISTRIBUTIONS_WORD: &str = "dsl.distros=";

/// The kernel command line's word that names the drives of the host, by letter.
pub const DRIVES_WORD: &str = "dsl.drives=";

/// A distribution on the host: its id and the folder its disk is in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Distribution {
    pub id: String,
    pub folder: PathBuf,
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
}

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
    pub container: Option<&'a str>,
    /// The installed distributions, in the order they were installed.
    pub distributions: &'a [Distribution],
    /// The host's drives a distribution sees: the letter and the drive's root.
    pub drives: &'a [(char, PathBuf)],
    /// The programs of the host the guest reaches, by name and pipe, from DSL's parts
    /// ([`crate::parts`]).
    pub links: &'a [(String, String)],
}

/// The kernel process's arguments.
pub fn plan(start: &Start<'_>) -> Result<Plan, NotStarted> {
    if start.distributions.is_empty() {
        return Err(NotStarted::NoDistribution);
    }
    let mut arguments = Vec::new();
    if let Some(container) = start.container {
        arguments.extend(["--inside".to_owned(), container.to_owned()]);
    }
    arguments.extend(["--guest-name".to_owned(), GUEST_NAME.to_owned()]);
    arguments.extend([
        "--first-files".to_owned(),
        start.first_files.display().to_string(),
    ]);
    for distribution in start.distributions {
        arguments.extend([
            "--folder".to_owned(),
            format!(
                "{DISTRIBUTION_FOLDER}{}={}",
                distribution.id,
                distribution.folder.display()
            ),
        ]);
    }
    for (letter, root) in start.drives {
        arguments.extend([
            "--folder".to_owned(),
            format!(
                "{DRIVE_FOLDER}{}={}",
                letter.to_ascii_lowercase(),
                root.display()
            ),
        ]);
    }
    for (name, pipe) in start.links {
        arguments.extend(["--link".to_owned(), format!("{name}={pipe}")]);
    }
    // The end of the input is the power button: the kernel is asked to power off, and each
    // distribution's systemd stops its units.
    arguments.push("--power-button".to_owned());
    arguments.push(start.image.display().to_string());
    let ids: Vec<&str> = start.distributions.iter().map(|d| d.id.as_str()).collect();
    let mut line = vec![format!("{DISTRIBUTIONS_WORD}{}", ids.join(","))];
    for id in &ids {
        line.push(format!(
            "hosted_disk_writable={id}={DISTRIBUTION_FOLDER}{id}/{DISK_FILE}"
        ));
    }
    let letters: Vec<String> = start
        .drives
        .iter()
        .map(|(letter, _)| letter.to_ascii_lowercase().to_string())
        .collect();
    if !letters.is_empty() {
        line.push(format!("{DRIVES_WORD}{}", letters.join(",")));
    }
    line.push("quiet".to_owned());
    arguments.push(line.join(" "));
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
                folder: "D:/dsl/ubuntu-26.04".into(),
            },
            Distribution {
                id: "zorin-18-core".into(),
                folder: "D:/dsl/zorin-18-core".into(),
            },
        ]
    }

    #[test]
    fn l_fr1_two_distributions_run_on_one_kernel_process() {
        let distributions = distributions();
        let links = [("dsl-example".to_owned(), r"\\.\pipe\dsl-example".to_owned())];
        let start = Start {
            program: Path::new("dsx-process-kernel.exe"),
            image: Path::new("dsl-kernel"),
            first_files: Path::new("dsl-first-files.cpio"),
            container: Some("dsl"),
            distributions: &distributions,
            drives: &[('C', "C:/".into())],
            links: &links,
        };
        let plan = plan(&start).unwrap();
        let folders: Vec<_> = plan
            .arguments
            .windows(2)
            .filter(|pair| pair[0] == "--folder")
            .map(|pair| pair[1].clone())
            .collect();
        assert_eq!(folders.len(), 3);
        assert!(folders[0].starts_with("distro-ubuntu-26.04="));
        assert!(folders[1].starts_with("distro-zorin-18-core="));
        assert_eq!(folders[2], "drive-c=C:/");
        assert!(plan
            .arguments
            .contains(&r"dsl-example=\\.\pipe\dsl-example".to_owned()));
        assert_eq!(
            plan.arguments.last().unwrap(),
            "dsl.distros=ubuntu-26.04,zorin-18-core \
             hosted_disk_writable=ubuntu-26.04=distro-ubuntu-26.04/root.ext4 \
             hosted_disk_writable=zorin-18-core=distro-zorin-18-core/root.ext4 \
             dsl.drives=c quiet"
        );
        // No memory is set aside: the kernel's process grows as the guest uses memory.
        assert!(!plan.arguments.iter().any(|a| a == "--memory"));
    }

    #[test]
    fn no_distribution_starts_no_kernel() {
        let start = Start {
            program: Path::new("k"),
            image: Path::new("i"),
            first_files: Path::new("f"),
            container: None,
            distributions: &[],
            drives: &[],
            links: &[],
        };
        assert_eq!(plan(&start), Err(NotStarted::NoDistribution));
    }
}
