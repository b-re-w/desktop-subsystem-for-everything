//! Puts a desktop's tree into the distribution that runs, and runs programs of the distribution for those of
//! a desktop. See [`super::desktop`].

use std::collections::BTreeSet;
use std::fs::{self, File};
use std::io::{self, ErrorKind};
use std::os::fd::AsRawFd;
use std::os::unix::fs::{symlink, PermissionsExt};
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::desktop::{
    environment_outside, names, passwd, tree, units, Outside, BIN, PROGRAMS, SHARED, SHELL, SYSTEM,
    TREES,
};
use crate::root::Root;
use crate::shares::{another, attach, mount_at, within};
use crate::units::PROGRAM;
use crate::user::{self, User};

/// What `/etc/passwd` and `/etc/localtime` of a desktop lead to.
pub const USERS: &str = "/run/dsl/programs/passwd";
pub const LOCAL_TIME: &str = "/run/dsl/programs/localtime";

/// Where systemd looks for units that no disk has.
const RUNTIME: &str = "/run/systemd/system";

/// Where the homes are seen that a desktop had while it was a system of its own.
fn old_homes(name: &str) -> String {
    format!("{}.homes", tree(name))
}

/// `path` of the distribution whose files are at `root`.
fn at(root: &Path, path: &str) -> PathBuf {
    root.join(path.trim_start_matches('/'))
}

/// This thread's number.
fn number() -> libc::c_long {
    // SAFETY: takes nothing and cannot fail.
    unsafe { libc::syscall(libc::SYS_gettid) }
}

/// Has the file `path` say `text`, never half of it.
fn write_new(path: &Path, text: &str) -> io::Result<()> {
    if fs::read_to_string(path).is_ok_and(|now| now == text) {
        return Ok(());
    }
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let new = path.with_file_name(format!(".{name}.{}", number()));
    fs::write(&new, text)?;
    fs::set_permissions(&new, fs::Permissions::from_mode(0o644))?;
    fs::rename(new, path)
}

/// Has a link at `path` that leads to `target`.
fn lead(path: &Path, target: &Path) -> io::Result<()> {
    if fs::read_link(path).is_ok_and(|now| now == target) {
        return Ok(());
    }
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    // Two threads may see to the same link.
    let own = format!(".{name}.{}", number());
    let new = path.with_file_name(own);
    match fs::remove_file(&new) {
        Err(why) if why.kind() != ErrorKind::NotFound => return Err(why),
        _ => symlink(target, &new)?,
    }
    fs::rename(new, path)
}

/// Has the desktops know the users, their shell and the time zone that the distribution at `root` has now.
pub fn follow(root: &Path) -> io::Result<()> {
    fs::create_dir_all(at(root, PROGRAMS))?;
    let files = Root::open(root)?;
    let users = crate::tree::Tree::text(&files, "/etc/passwd", user::MOST).unwrap_or_default();
    write_new(&at(root, USERS), &passwd(&users))?;
    let zone = fs::read_link(root.join("etc/localtime"));
    let zone = zone.unwrap_or_else(|_| "/usr/share/zoneinfo/Etc/UTC".into());
    // It is read from another folder than the one it was written for.
    let zone = zone.strip_prefix("..").map_or(zone.clone(), |below| {
        Path::new("/").join(below.strip_prefix("..").unwrap_or(below))
    });
    lead(&at(root, LOCAL_TIME), &zone)?;
    lead(&at(root, SHELL), Path::new(PROGRAM))
}

/// Has the folder [`PROGRAMS`] of the distribution at `root` have what was found, and no more.
pub fn lend(root: &Path, found: &Outside) -> io::Result<()> {
    follow(root)?;
    let (apps, programs) = (at(root, PROGRAMS).join("applications"), at(root, BIN));
    fs::create_dir_all(&apps)?;
    fs::create_dir_all(&programs)?;
    for (name, text) in &found.apps {
        write_new(&apps.join(name), text)?;
    }
    for name in &found.programs {
        lead(&programs.join(name), Path::new(PROGRAM))?;
    }
    keep(&apps, |name| found.apps.contains_key(name))?;
    keep(&programs, |name| found.programs.contains(name))?;
    for folder in ["icons", "pixmaps"] {
        let of_system = format!("{SYSTEM}/usr/share/{folder}");
        lead(&at(root, PROGRAMS).join(folder), Path::new(&of_system))?;
    }
    Ok(())
}

/// Deletes the files of `folder` that `stays` does not name.
fn keep(folder: &Path, stays: impl Fn(&str) -> bool) -> io::Result<()> {
    for entry in fs::read_dir(folder)? {
        let entry = entry?;
        if !entry.file_name().to_str().is_some_and(&stays) {
            fs::remove_file(entry.path())?;
        }
    }
    Ok(())
}

/// Whether something is mounted at `path` in the distribution whose mounts this thread has. Its first program is
/// asked about, as this thread has no number among the distribution's processes.
fn is_mounted(path: &str) -> io::Result<bool> {
    let mounts = fs::read_to_string("/proc/1/mountinfo")?;
    Ok((mounts.lines()).any(|line| line.split(' ').nth(4) == Some(path)))
}

/// Shows the desktop `name`, whose files are mounted at `from` in this program's namespace, in the distribution whose
/// first program is `systemd`.
pub fn show(systemd: i32, from: &Path, name: &str) -> io::Result<()> {
    let mount = another(&File::open(from)?.into())?;
    let place = tree(name);
    within(systemd, || {
        for folder in [
            place.as_str(),
            &format!("{SYSTEM}/etc"),
            &format!("{SYSTEM}/usr"),
        ] {
            fs::create_dir_all(folder)?;
        }
        // Otherwise a tree, which has `/run` in it, would be seen in itself.
        if !is_mounted(TREES)? {
            let all = Path::new(TREES);
            mount_at(TREES, all, "", libc::MS_BIND, "")?;
            mount_at("none", all, "", libc::MS_PRIVATE, "")?;
            fs::create_dir_all(&place)?;
        }
        attach(&mount, &File::open(&place)?)?;
        let done = fill(name);
        if done.is_err() {
            let _ = detach(&place);
        }
        done
    })
}

/// Puts what is the distribution's into the tree of `name`. What is mounted in the distribution later comes there
/// too, and nothing that is unmounted in the tree goes in the distribution.
fn fill(name: &str) -> io::Result<()> {
    let place = tree(name);
    let bind = |from: &str, to: &str, flags: libc::c_ulong| {
        let to = PathBuf::from(format!("{place}{to}"));
        mount_at(from, &to, "", libc::MS_BIND | flags, "")?;
        mount_at("none", &to, "", libc::MS_SLAVE | flags, "")
    };
    let homes = format!("{place}/home");
    let has_homes = |folder: &str| fs::read_dir(folder).is_ok_and(|mut all| all.next().is_some());
    if has_homes(&homes) {
        let old = old_homes(name);
        fs::create_dir_all(&old)?;
        mount_at(&homes, Path::new(&old), "", libc::MS_BIND, "")?;
    }
    for folder in SHARED {
        let there = format!("{place}{folder}");
        if Path::new(folder).is_dir() && Path::new(&there).is_dir() {
            bind(folder, folder, libc::MS_REC)?;
        }
    }
    // Not with what is mounted there, which has this tree in it. These are what programs need of that.
    bind("/run", "/run", 0)?;
    for folder in ["/run/dsl/parts", "/run/lock"] {
        if is_mounted(folder)? {
            bind(folder, folder, libc::MS_REC)?;
        }
    }
    bind("/etc", &format!("{SYSTEM}/etc"), 0)?;
    bind("/usr", &format!("{SYSTEM}/usr"), 0)
}

fn detach(place: &str) -> io::Result<()> {
    let place = std::ffi::CString::new(place)?;
    // SAFETY: a NUL-terminated path.
    match unsafe { libc::umount2(place.as_ptr(), libc::MNT_DETACH) } {
        0 => Ok(()),
        _ => Err(io::Error::last_os_error()),
    }
}

/// Takes the desktop `name` out of the distribution whose first program is `systemd`. Nothing runs in it.
pub fn take_away(systemd: i32, name: &str) -> io::Result<()> {
    within(systemd, || {
        let old = old_homes(name);
        if is_mounted(&old)? {
            detach(&old)?;
            fs::remove_dir(&old)?;
        }
        let place = tree(name);
        detach(&place)?;
        fs::remove_dir(&place)
    })
}

/// Has the bus of `user` in the desktop `name` be there, in the distribution that this program runs in, and gives
/// what the desktop calls itself.
pub fn prepare(name: &str, user: &User) -> io::Result<String> {
    follow(Path::new("/"))?;
    let called = names(&Root::open(Path::new(&tree(name)))?);
    let units = units(name, user.uid, &called);
    for (unit, text) in &units {
        write_new(&Path::new(RUNTIME).join(unit), text)?;
    }
    let started = Command::new("systemctl")
        .args(["start", &units[0].0])
        .stdin(std::process::Stdio::null())
        .output()?;
    match started.status.success() {
        true => Ok(called),
        false => Err(io::Error::other(
            String::from_utf8_lossy(&started.stderr).trim().to_owned(),
        )),
    }
}

/// What this program was run as, when that is one of the links in [`PROGRAMS`]: the kernel says it itself, whatever
/// whoever ran it calls it.
pub fn called_as() -> Option<String> {
    // SAFETY: the kernel's own text for this program, which stays.
    let name = unsafe {
        let name = libc::getauxval(libc::AT_EXECFN) as *const libc::c_char;
        if name.is_null() {
            return None;
        }
        std::ffi::CStr::from_ptr(name)
    };
    let name = name.to_str().ok()?;
    name.starts_with(&format!("{PROGRAMS}/"))
        .then(|| name.to_owned())
}

/// Runs the program `name`, which is one of the links in [`PROGRAMS`], in the distribution.
pub fn run_link(name: &str, arguments: &[std::ffi::OsString]) -> Result<i32, String> {
    if name != SHELL {
        let program = name.rsplit('/').next().unwrap_or(name);
        return outside(program.as_ref(), arguments);
    }
    let users = fs::read_to_string(format!("{SYSTEM}/etc/passwd"))
        .map_err(|why| format!("the distribution's users are not known: {why}"))?;
    // SAFETY: takes nothing and cannot fail.
    let uid = unsafe { libc::getuid() };
    let of_user = |line: &&str| line.split(':').nth(2) == Some(&uid.to_string());
    let shell = users
        .lines()
        .find(of_user)
        .and_then(|line| line.rsplit(':').next());
    let shell = shell.filter(|shell| !shell.is_empty()).unwrap_or("/bin/sh");
    outside(shell.as_ref(), arguments)
}

/// The signals that are passed on to a program of the distribution.
const PASSED: [libc::c_int; 6] = [
    libc::SIGTERM,
    libc::SIGINT,
    libc::SIGHUP,
    libc::SIGQUIT,
    libc::SIGUSR1,
    libc::SIGUSR2,
];

/// Runs `program` with `arguments` in the distribution, for a program of a desktop, and gives the code it ended with.
///
/// The user's own systemd runs there, and starts it: with this program's input and outputs, or in a terminal of its
/// own whose bytes are carried when this one has a terminal, as only so its keys that stop programs work.
pub fn outside(program: &std::ffi::OsStr, arguments: &[std::ffi::OsString]) -> Result<i32, String> {
    // SAFETY: plain calls.
    let (uid, has_terminal) = unsafe {
        let uid = libc::getuid();
        (uid, (0..3).all(|file| libc::isatty(file) == 1))
    };
    let environment = environment_outside(
        std::env::vars_os().filter_map(|(name, value)| {
            Some((name.into_string().ok()?, value.into_string().ok()?))
        }),
        uid,
    );
    let unit = format!("dsl-outside-{}-{}", std::process::id(), started());
    let mut command = Command::new("systemd-run");
    command.env_clear().envs(&environment);
    if uid != 0 {
        command.arg("--user");
    }
    command
        .args(["--quiet", "--collect", "--wait", "--expand-environment=no"])
        .arg(if has_terminal { "--pty" } else { "--pipe" })
        .arg(format!("--unit={unit}"))
        // What it leaves running goes on, as it would here.
        .arg("--property=KillMode=process");
    if let Ok(folder) = std::env::current_dir() {
        // The distribution may not have the folder.
        let folder = folder.display();
        command.arg(format!("--property=WorkingDirectory=-{folder}"));
    }
    // By their names alone: others may read the words of a command, and not its variables.
    command.args(environment.keys().map(|name| format!("--setenv={name}")));
    // Where the program is, is looked up there.
    command
        .args(["--", "/usr/bin/env"])
        .arg(program)
        .args(arguments);
    wait(command, uid, &format!("{unit}.service")).map_err(|why| format!("systemd-run: {why}"))
}

/// When this process began, by the kernel's clock: with its number, a name that no other has.
fn started() -> String {
    let status = fs::read_to_string("/proc/self/stat").unwrap_or_default();
    let after = status
        .rsplit_once(')')
        .map(|(_, rest)| rest)
        .unwrap_or_default();
    after.split_whitespace().nth(19).unwrap_or("0").to_owned()
}

/// Runs `command` to its end, and passes the signals of [`PASSED`] on to `unit`.
fn wait(mut command: Command, uid: u32, unit: &str) -> io::Result<i32> {
    // SAFETY: sets of this call's own, made empty before they are used.
    let (signals, before) = unsafe {
        let mut signals: libc::sigset_t = std::mem::zeroed();
        let mut before: libc::sigset_t = std::mem::zeroed();
        libc::sigemptyset(&mut signals);
        for signal in PASSED.into_iter().chain([libc::SIGCHLD]) {
            libc::sigaddset(&mut signals, signal);
        }
        if libc::sigprocmask(libc::SIG_BLOCK, &signals, &mut before) != 0 {
            return Err(io::Error::last_os_error());
        }
        (signals, before)
    };
    // SAFETY: one system call, with a set that outlives it.
    unsafe {
        command.pre_exec(move || {
            match libc::sigprocmask(libc::SIG_SETMASK, &before, std::ptr::null_mut()) {
                0 => Ok(()),
                _ => Err(io::Error::last_os_error()),
            }
        });
    }
    let mut child = command.spawn()?;
    loop {
        if let Some(ended) = child.try_wait()? {
            return Ok(ended
                .code()
                .unwrap_or_else(|| 128 + ended.signal().unwrap_or(0)));
        }
        // SAFETY: the set above, and no place for what the signal says of itself.
        let signal = unsafe { libc::sigwaitinfo(&signals, std::ptr::null_mut()) };
        if PASSED.contains(&signal) {
            let mut tell = Command::new("systemctl");
            if uid != 0 {
                tell.arg("--user");
            }
            let _ = tell
                .args(["kill", &format!("--signal={signal}"), unit])
                .status();
        }
    }
}

/// The processes that have the tree of `name` as their root, in the distribution whose first program is `systemd`, by
/// this program's numbers.
pub fn running(systemd: i32, name: &str) -> io::Result<Vec<i32>> {
    let place = Root::open(Path::new(&format!("/proc/{systemd}/root")))?
        .at(&tree(name), libc::O_PATH | libc::O_DIRECTORY)?;
    let number = |file: &File| -> io::Result<(u64, u64)> {
        use std::os::unix::fs::MetadataExt;
        let about = file.metadata()?;
        Ok((about.dev(), about.ino()))
    };
    let own = number(&place)?;
    let mut found = Vec::new();
    for entry in fs::read_dir("/proc")?.flatten() {
        let Some(pid) = entry
            .file_name()
            .to_str()
            .and_then(|name| name.parse().ok())
        else {
            continue;
        };
        // One that ended meanwhile has no root.
        let root = fs::metadata(entry.path().join("root"));
        use std::os::unix::fs::MetadataExt;
        if root.is_ok_and(|about| (about.dev(), about.ino()) == own) {
            found.push(pid);
        }
    }
    Ok(found)
}

/// Ends all that runs in the desktop `name`: each is asked to, and has as long as systemd gives the programs of a
/// session, or is ended at once by `force`.
pub fn end(systemd: i32, name: &str, force: bool) -> io::Result<()> {
    const PATIENCE: std::time::Duration = std::time::Duration::from_secs(10);
    let begin = std::time::Instant::now();
    let mut told = BTreeSet::new();
    loop {
        let all = running(systemd, name)?;
        if all.is_empty() {
            return Ok(());
        }
        let left = PATIENCE.saturating_sub(begin.elapsed());
        let by_force = force || left.is_zero();
        let mut waits = Vec::new();
        for pid in all {
            // SAFETY: takes no pointer and gives a new descriptor.
            let process = unsafe { libc::syscall(libc::SYS_pidfd_open, pid, 0) } as i32;
            if process < 0 {
                continue;
            }
            // SAFETY: just made, and nobody else's.
            let process: std::os::fd::OwnedFd =
                unsafe { std::os::fd::FromRawFd::from_raw_fd(process) };
            if by_force || told.insert(pid) {
                let signal = if by_force {
                    libc::SIGKILL
                } else {
                    libc::SIGTERM
                };
                // SAFETY: an open descriptor of a process, and no more about the signal.
                unsafe {
                    libc::syscall(
                        libc::SYS_pidfd_send_signal,
                        process.as_raw_fd(),
                        signal,
                        std::ptr::null::<libc::siginfo_t>(),
                        0,
                    )
                };
            }
            waits.push(process);
        }
        for process in &waits {
            let mut wait = libc::pollfd {
                fd: process.as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            };
            let left = match by_force {
                true => -1,
                false => PATIENCE.saturating_sub(begin.elapsed()).as_millis() as i32,
            };
            // SAFETY: one valid pollfd.
            unsafe { libc::poll(&mut wait, 1, left) };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    fn folder(name: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!("dsl-desktop-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("etc")).unwrap();
        root
    }

    #[test]
    fn x_fr39_what_is_installed_and_removed_comes_and_goes_in_the_desktops() {
        let root = folder("lend");
        let found = |names: &[&str]| Outside {
            apps: BTreeMap::from_iter(
                names
                    .iter()
                    .map(|name| (format!("{name}.desktop"), format!("Exec={name}\n"))),
            ),
            programs: names.iter().map(|name| (*name).to_owned()).collect(),
        };
        lend(&root, &found(&["a", "b"])).unwrap();
        lend(&root, &found(&["b", "c"])).unwrap();
        let names = |place: &str| {
            let all = fs::read_dir(at(&root, place)).unwrap();
            let mut names: Vec<String> = all
                .map(|one| one.unwrap().file_name().into_string().unwrap())
                .collect();
            names.sort();
            names
        };
        assert_eq!(names(BIN), ["b", "c"]);
        assert_eq!(
            names("/run/dsl/programs/applications"),
            ["b.desktop", "c.desktop"]
        );
        let link = fs::read_link(at(&root, BIN).join("c")).unwrap();
        assert_eq!(link, Path::new(PROGRAM));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn x_fr39_the_time_zone_leads_to_the_same_place_from_a_desktop() {
        let root = folder("zone");
        for target in [
            "../usr/share/zoneinfo/Asia/Seoul",
            "/usr/share/zoneinfo/Asia/Seoul",
        ] {
            let _ = fs::remove_file(root.join("etc/localtime"));
            symlink(target, root.join("etc/localtime")).unwrap();
            follow(&root).unwrap();
            assert_eq!(
                fs::read_link(at(&root, LOCAL_TIME)).unwrap(),
                Path::new("/usr/share/zoneinfo/Asia/Seoul")
            );
        }
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn x_fr39_the_code_and_the_signal_of_a_program_outside_are_passed() {
        let mut command = Command::new("sh");
        command.args(["-c", "exit 7"]);
        assert_eq!(wait(command, 1, "none").unwrap(), 7);
        let mut command = Command::new("sh");
        command.args(["-c", "kill -9 $$"]);
        assert_eq!(wait(command, 1, "none").unwrap(), 128 + 9);
    }
}
