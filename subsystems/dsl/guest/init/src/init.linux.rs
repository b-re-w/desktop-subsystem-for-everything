//! The first process of DSL's guest.

use std::ffi::CString;
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use crate::units::{self, Entry};

/// Where each distribution's disk is mounted, in the first namespace.
const DISTRIBUTIONS: &str = "/distros";

/// The programs of DSL's parts, in the guest's first files.
const PARTS: &str = "/dsl";

/// Where a distribution sees them.
const PARTS_IN_DISTRIBUTION: &str = "run/dsl/parts";

/// Where the upper layers of the overlays are, in the distribution's `/run`.
const OVERLAYS: &str = "run/dsl/overlays";

fn fail(what: &str) -> io::Error {
    let error = io::Error::last_os_error();
    io::Error::new(error.kind(), format!("{what}: {error}"))
}

fn c(text: &str) -> CString {
    CString::new(text).expect("no NUL in a name DSL makes")
}

fn c_path(path: &Path) -> CString {
    CString::new(path.as_os_str().as_bytes()).expect("no NUL in a path DSL makes")
}

/// `mount(2)`, making the target folder first.
fn mount(
    source: &str,
    target: &Path,
    kind: &str,
    flags: libc::c_ulong,
    data: &str,
) -> io::Result<()> {
    std::fs::create_dir_all(target)?;
    let (source_c, target_c, kind_c, data_c) = (c(source), c_path(target), c(kind), c(data));
    // SAFETY: every pointer is a NUL-terminated string that outlives the call.
    let done = unsafe {
        libc::mount(
            source_c.as_ptr(),
            target_c.as_ptr(),
            if kind.is_empty() {
                std::ptr::null()
            } else {
                kind_c.as_ptr()
            },
            flags,
            if data.is_empty() {
                std::ptr::null()
            } else {
                data_c.as_ptr().cast()
            },
        )
    };
    if done != 0 {
        return Err(fail(&format!("mounting {source} at {}", target.display())));
    }
    Ok(())
}

/// The words of the kernel's command line that DSL reads.
struct CommandLine {
    distributions: Vec<String>,
    drives: Vec<char>,
}

fn command_line() -> CommandLine {
    let text = std::fs::read_to_string("/proc/cmdline").unwrap_or_default();
    let mut line = CommandLine {
        distributions: Vec::new(),
        drives: Vec::new(),
    };
    for word in text.split_whitespace() {
        if let Some(ids) = word.strip_prefix("dsl.distros=") {
            line.distributions = ids
                .split(',')
                .filter(|id| !id.is_empty())
                .map(str::to_owned)
                .collect();
        } else if let Some(letters) = word.strip_prefix("dsl.drives=") {
            line.drives = letters
                .split(',')
                .filter_map(|l| l.chars().next())
                .collect();
        }
    }
    line
}

/// The host's DNS servers, as the kernel's own `/etc/resolv.conf` has them from the host.
fn nameservers() -> Vec<String> {
    std::fs::read_to_string("/etc/resolv.conf")
        .unwrap_or_default()
        .lines()
        .filter_map(|line| line.strip_prefix("nameserver "))
        .map(|server| server.trim().to_owned())
        .collect()
}

/// Puts a file outside `/run` into the distribution: the nearest folder of the distribution's
/// own that holds it gets an overlay whose upper layer is in the distribution's `/run`, which is
/// memory. The distribution's disk is not written.
fn overlay(
    root: &Path,
    path: &str,
    bytes: &[u8],
    mode: u32,
    made: &mut Vec<PathBuf>,
) -> io::Result<()> {
    let relative = Path::new(path.trim_start_matches('/'));
    let mut folder = relative.parent().unwrap_or(Path::new("")).to_path_buf();
    while !root.join(&folder).is_dir() {
        folder = folder.parent().unwrap_or(Path::new("")).to_path_buf();
    }
    let first = folder.components().next().map(|c| c.as_os_str().to_owned());
    if folder.as_os_str().is_empty()
        || matches!(
            first.as_deref().and_then(|f| f.to_str()),
            Some("run" | "proc" | "sys" | "dev")
        )
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("{path} would cover the root or a file system of the kernel's"),
        ));
    }
    if !made.iter().any(|done| folder.starts_with(done)) {
        let layer = root.join(OVERLAYS).join(made.len().to_string());
        let (upper, work) = (layer.join("upper"), layer.join("work"));
        std::fs::create_dir_all(&upper)?;
        std::fs::create_dir_all(&work)?;
        let lower = root.join(&folder);
        mount(
            "overlay",
            &lower,
            "overlay",
            0,
            &format!(
                "lowerdir={},upperdir={},workdir={}",
                lower.display(),
                upper.display(),
                work.display()
            ),
        )?;
        made.push(folder);
    }
    let target = root.join(relative);
    std::fs::create_dir_all(target.parent().expect("a file's folder"))?;
    std::fs::write(&target, bytes)?;
    std::fs::set_permissions(&target, std::fs::Permissions::from_mode(mode))
}

/// What a distribution's root gets before its systemd starts.
fn prepare_root(root: &Path, drives: &[char], nameservers: &[String]) -> io::Result<()> {
    let quiet = libc::MS_NOSUID | libc::MS_NODEV | libc::MS_NOEXEC;
    mount("proc", &root.join("proc"), "proc", quiet, "")?;
    mount("sysfs", &root.join("sys"), "sysfs", quiet, "")?;
    mount("cgroup2", &root.join("sys/fs/cgroup"), "cgroup2", quiet, "")?;
    mount(
        "devtmpfs",
        &root.join("dev"),
        "devtmpfs",
        libc::MS_NOSUID,
        "mode=0755",
    )?;
    mount(
        "devpts",
        &root.join("dev/pts"),
        "devpts",
        libc::MS_NOSUID | libc::MS_NOEXEC,
        "newinstance,ptmxmode=0666,mode=0620",
    )?;
    mount(
        "tmpfs",
        &root.join("run"),
        "tmpfs",
        libc::MS_NOSUID | libc::MS_NODEV,
        "mode=0755",
    )?;
    if Path::new(PARTS).is_dir() {
        let parts = root.join(PARTS_IN_DISTRIBUTION);
        mount(PARTS, &parts, "", libc::MS_BIND | libc::MS_REC, "")?;
        mount(
            "none",
            &parts,
            "",
            libc::MS_BIND | libc::MS_REMOUNT | libc::MS_RDONLY,
            "",
        )?;
    }
    for letter in drives {
        mount(
            &format!("drive-{letter}"),
            &root.join(format!("mnt/{letter}")),
            "hosted",
            libc::MS_NOSUID | libc::MS_NODEV,
            "",
        )?;
    }
    let mut overlaid = Vec::new();
    for entry in units::entries(nameservers, false, &crate::parts::additions()) {
        match entry {
            Entry::File { path, text } => {
                let path = root.join(path.trim_start_matches('/'));
                std::fs::create_dir_all(path.parent().expect("a path under /run"))?;
                std::fs::write(&path, text)?;
            }
            Entry::Mask { path } => link(root, &path, "/dev/null")?,
            Entry::Link { path, target } => link(root, &path, &target)?,
            Entry::Overlaid { path, text, mode } => {
                overlay(root, &path, &text, mode, &mut overlaid)?
            }
        }
    }
    Ok(())
}

fn link(root: &Path, path: &str, target: &str) -> io::Result<()> {
    let path = root.join(path.trim_start_matches('/'));
    std::fs::create_dir_all(path.parent().expect("a path under /run"))?;
    let _ = std::fs::remove_file(&path);
    std::os::unix::fs::symlink(target, &path)
}

/// Starts one distribution. Its systemd is the first process of a namespace of process numbers
/// of its own, and the child this returns waits for it.
fn start(id: &str, drives: &[char], nameservers: &[String]) -> io::Result<libc::pid_t> {
    let root = PathBuf::from(DISTRIBUTIONS).join(id);
    mount(&format!("/dev/{id}"), &root, "ext4", libc::MS_NOATIME, "")?;
    // SAFETY: the first process has no other thread.
    let keeper = unsafe { libc::fork() };
    if keeper < 0 {
        return Err(fail("fork"));
    }
    if keeper > 0 {
        return Ok(keeper);
    }
    let result = (|| -> io::Result<()> {
        let flags = libc::CLONE_NEWNS
            | libc::CLONE_NEWUTS
            | libc::CLONE_NEWIPC
            | libc::CLONE_NEWCGROUP
            | libc::CLONE_NEWPID;
        // SAFETY: changes this process's own namespaces.
        if unsafe { libc::unshare(flags) } != 0 {
            return Err(fail("unshare"));
        }
        // The new namespace of process numbers begins with the next child.
        // SAFETY: a single-threaded child.
        let first = unsafe { libc::fork() };
        if first < 0 {
            return Err(fail("fork into the namespace"));
        }
        if first > 0 {
            let mut status = 0;
            // SAFETY: waits for its own child.
            unsafe { libc::waitpid(first, &mut status, 0) };
            std::process::exit(0);
        }
        mount(
            "none",
            Path::new("/"),
            "",
            libc::MS_REC | libc::MS_PRIVATE,
            "",
        )?;
        prepare_root(&root, drives, nameservers)?;
        let host = c(id);
        // SAFETY: a NUL-terminated name of this length.
        if unsafe { libc::sethostname(host.as_ptr(), id.len()) } != 0 {
            return Err(fail("sethostname"));
        }
        std::env::set_current_dir(&root)?;
        let dot = c(".");
        // SAFETY: the distribution's root becomes this process's.
        if unsafe { libc::chroot(dot.as_ptr()) } != 0 {
            return Err(fail("chroot"));
        }
        std::env::set_current_dir("/")?;
        let arguments: Vec<CString> = units::systemd_arguments().iter().map(|a| c(a)).collect();
        let mut argv: Vec<*const libc::c_char> = arguments.iter().map(|a| a.as_ptr()).collect();
        argv.push(std::ptr::null());
        // systemd runs as in a container: it leaves the hardware to the host.
        let environment = [
            c("container=dsl"),
            c("PATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin"),
        ];
        let mut envp: Vec<*const libc::c_char> = environment.iter().map(|e| e.as_ptr()).collect();
        envp.push(std::ptr::null());
        // SAFETY: NUL-terminated arrays of NUL-terminated strings.
        unsafe { libc::execve(argv[0], argv.as_ptr(), envp.as_ptr()) };
        Err(fail("starting systemd"))
    })();
    if let Err(error) = result {
        eprintln!("dsl-init: {id} cannot start: {error}");
    }
    std::process::exit(1);
}

pub fn main() {
    if std::process::id() != 1 {
        eprintln!("dsl-init is the guest's first process, and runs only as that");
        std::process::exit(1);
    }
    let base = || -> io::Result<()> {
        mount("proc", Path::new("/proc"), "proc", 0, "")?;
        mount("sysfs", Path::new("/sys"), "sysfs", 0, "")?;
        mount("devtmpfs", Path::new("/dev"), "devtmpfs", 0, "mode=0755")?;
        mount("cgroup2", Path::new("/sys/fs/cgroup"), "cgroup2", 0, "")?;
        Ok(())
    };
    if let Err(error) = base() {
        eprintln!("dsl-init: {error}");
    }
    let line = command_line();
    let nameservers = nameservers();
    let mut keepers = 0;
    for id in &line.distributions {
        match start(id, &line.drives, &nameservers) {
            Ok(_) => keepers += 1,
            Err(error) => eprintln!("dsl-init: {id} cannot start: {error}"),
        }
    }
    if keepers == 0 {
        eprintln!("dsl-init: no distribution runs");
    }
    // The first process takes every orphan's end. When nothing is left to run (every
    // distribution's systemd stopped, as at the power button), the guest powers off.
    loop {
        let mut status = 0;
        // SAFETY: waits for any child.
        let pid = unsafe { libc::waitpid(-1, &mut status, 0) };
        if pid < 0 && io::Error::last_os_error().raw_os_error() == Some(libc::ECHILD) {
            // SAFETY: nothing runs any more.
            unsafe {
                libc::sync();
                libc::reboot(libc::RB_POWER_OFF);
            }
        }
    }
}
