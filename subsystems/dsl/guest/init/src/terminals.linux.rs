//! The serial ports of the host's adapters in the systems of the distribution: `/dev/ttyUSB0`,
//! `/dev/ttyACM0`, and names that stay an adapter's own below `/dev/serial/by-id`.
//!
//! The kernel makes the terminals in its own `/dev`, and each system has one of its own. Linux's udev does
//! the rest on other computers, and does not run here. So who has a terminal, and what it is called, is as
//! its rules say (`50-udev-default.rules`, `60-serial.rules`): root and the group `dialout`, and a name of
//! what the adapter says of itself.
//!
//! The kernel tells of a terminal by its `/dev` (inotify), so nothing wakes for any other device. The
//! system's own files are read for the group, which may take a while. A process of its own does that, and
//! the guest's first program hears its end as that of any other child.

use std::collections::BTreeMap;
use std::ffi::CString;
use std::fs::{self, File};
use std::io;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::fs::{chown, symlink, FileTypeExt, MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::Command;

use dsl_integration::root::{path_of, Root};
use dsl_integration::tree::Tree;

/// The word with which this program is run once more for the systems that are named after it.
pub const TERMINALS: &str = "serial-ports";

/// Where the names are, in a system's `/dev`.
const NAMES: &str = "serial/by-id";
/// Who has a terminal beside root: `uucp` where a distribution has no `dialout`.
const GROUPS: [&str; 2] = ["dialout", "uucp"];
/// The longest list of groups that is read.
const MOST: usize = 1 << 20;

/// Whether the kernel calls a serial port so.
fn is_port(name: &str) -> bool {
    ["ttyUSB", "ttyACM"].iter().any(|kind| {
        name.strip_prefix(kind)
            .is_some_and(|number| !number.is_empty() && number.bytes().all(|b| b.is_ascii_digit()))
    })
}

/// What hears of the ports, and has each system fit them.
#[derive(Default)]
pub struct Terminals {
    news: Option<OwnedFd>,
    /// Whether there was a port at all. Without one there is nothing to do for a system.
    any: bool,
    working: Option<libc::pid_t>,
    /// Whether something changed since that one began.
    again: bool,
}

impl Terminals {
    pub fn hear() -> Terminals {
        let dev = Path::new("/dev");
        Terminals {
            news: watch(dev)
                .inspect_err(|why| eprintln!("dsl-init: serial ports are not seen: {why}"))
                .ok(),
            any: ports(dev).is_ok_and(|ports| !ports.is_empty()),
            ..Terminals::default()
        }
    }

    /// What is waited for until something comes to `/dev` or goes.
    pub fn fd(&self) -> libc::c_int {
        self.news.as_ref().map_or(-1, |news| news.as_raw_fd())
    }

    /// Something came or went.
    pub fn heard(&mut self) {
        let Some(news) = &self.news else {
            return;
        };
        while let Some(names) = names_of(news) {
            // Without a name: some of it was lost, and may have been of a port.
            self.again |= names.is_empty() || names.iter().any(|name| is_port(name));
        }
        self.any |= self.again;
    }

    /// A system is up.
    pub fn show(&mut self) {
        self.again |= self.any;
    }

    /// Has the systems whose first processes are `systems` fit the ports, if something changed and nobody
    /// does it now.
    pub fn go_on(&mut self, systems: &[libc::pid_t]) {
        if self.working.is_some() || systems.is_empty() || !std::mem::take(&mut self.again) {
            return;
        }
        let begun = std::env::current_exe().and_then(|own| {
            let systems = systems.iter().map(|pid| pid.to_string());
            Command::new(own).arg(TERMINALS).args(systems).spawn()
        });
        match begun {
            Ok(child) => self.working = Some(child.id() as libc::pid_t),
            Err(why) => eprintln!("dsl-init: the systems do not see the serial ports: {why}"),
        }
    }

    /// The child `pid` ended. Whether it was that one.
    pub fn ended(&mut self, pid: libc::pid_t) -> bool {
        self.working.take_if(|one| *one == pid).is_some()
    }
}

fn watch(folder: &Path) -> io::Result<OwnedFd> {
    // SAFETY: plain flags; the descriptor it gives is this caller's alone.
    let news = unsafe {
        let made = libc::inotify_init1(libc::IN_CLOEXEC | libc::IN_NONBLOCK);
        if made < 0 {
            return Err(io::Error::last_os_error());
        }
        OwnedFd::from_raw_fd(made)
    };
    let events = libc::IN_CREATE | libc::IN_DELETE | libc::IN_ONLYDIR;
    // SAFETY: an open descriptor and a NUL-terminated path.
    let watched = unsafe {
        libc::inotify_add_watch(
            news.as_raw_fd(),
            crate::sys::c_path(folder).as_ptr(),
            events,
        )
    };
    match watched {
        0.. => Ok(news),
        _ => Err(io::Error::last_os_error()),
    }
}

/// The names in the next piece of news, none in place of one that was lost. `None` when nothing is there.
fn names_of(news: &OwnedFd) -> Option<Vec<String>> {
    const HEAD: usize = size_of::<libc::inotify_event>();
    let mut bytes = [0u8; 4096];
    // SAFETY: an open descriptor, and room of the length given.
    let read = unsafe { libc::read(news.as_raw_fd(), bytes.as_mut_ptr().cast(), bytes.len()) };
    let mut left = &bytes[..usize::try_from(read).ok().filter(|read| *read > 0)?];
    let mut names = Vec::new();
    while left.len() >= HEAD {
        // The last word of an event's head is how long its name is.
        let length = left[HEAD - 4..HEAD]
            .try_into()
            .map_or(0, u32::from_ne_bytes) as usize;
        let mask = left[4..8].try_into().map_or(0, u32::from_ne_bytes);
        if mask & libc::IN_Q_OVERFLOW != 0 {
            return Some(Vec::new());
        }
        let name = left.get(HEAD..HEAD + length).unwrap_or_default();
        let end = name.iter().position(|byte| *byte == 0);
        let name = &name[..end.unwrap_or(name.len())];
        names.push(String::from_utf8_lossy(name).into_owned());
        left = left.get(HEAD + length..).unwrap_or_default();
    }
    Some(names)
}

/// The ports in the folder `dev`, by name with their numbers.
fn ports(dev: &Path) -> io::Result<BTreeMap<String, libc::dev_t>> {
    let mut ports = BTreeMap::new();
    for entry in fs::read_dir(dev)? {
        let entry = entry?;
        let Some(name) = entry
            .file_name()
            .into_string()
            .ok()
            .filter(|it| is_port(it))
        else {
            continue;
        };
        // One that goes meanwhile is told of again.
        let Ok(about) = entry.metadata() else {
            continue;
        };
        if about.file_type().is_char_device() {
            ports.insert(name, about.rdev());
        }
    }
    Ok(ports)
}

/// The whole of the process that [`Terminals::go_on`] starts.
pub fn main() -> ! {
    let mut failed = false;
    for systemd in std::env::args().skip(2) {
        let done = Root::open(Path::new(&format!("/proc/{systemd}/root"))).and_then(|system| {
            let dev = system.at("/dev", libc::O_PATH | libc::O_DIRECTORY)?;
            let group = system.read("/etc/group", MOST).unwrap_or_default();
            fit(
                Path::new("/dev"),
                Path::new("/sys/class/tty"),
                &dev,
                group_in(&String::from_utf8_lossy(&group)),
            )
        });
        if let Err(why) = done {
            failed = true;
            eprintln!("dsl-init: a system does not see the serial ports: {why}");
        }
    }
    std::process::exit(i32::from(failed));
}

/// The number of the group that has the ports, by a system's `/etc/group`. It is root's without one.
fn group_in(groups: &str) -> libc::gid_t {
    let number = |wanted: &&str| {
        groups.lines().find_map(|line| {
            let mut fields = line.split(':');
            (fields.next() == Some(wanted)).then(|| fields.nth(1)?.parse().ok())?
        })
    };
    GROUPS.iter().find_map(number).unwrap_or(0)
}

/// Has the folder `dev` of a system have the ports that `own` has, for root and `group`, and their names
/// by what `class` says of them. A port whose owner or mode the system's user set stays so.
fn fit(own: &Path, class: &Path, dev: &File, group: libc::gid_t) -> io::Result<()> {
    let folder = PathBuf::from(path_of(dev));
    let there = ports(own)?;
    for (name, number) in ports(&folder)? {
        if there.get(&name) != Some(&number) {
            fs::remove_file(folder.join(name))?;
        }
    }
    // Its links lead nowhere out of it, whatever they say.
    let root = Root::open(&folder)?;
    for (name, number) in &there {
        make(dev, name, *number)?;
        give(&root, name, group)?;
    }
    name_them(&root, class, &there)
}

/// Makes the port `name` in `dev`, if it is not there.
fn make(dev: &File, name: &str, number: libc::dev_t) -> io::Result<()> {
    let name = CString::new(name)?;
    // SAFETY: an open folder and a NUL-terminated name.
    let made = unsafe {
        libc::mknodat(
            dev.as_raw_fd(),
            name.as_ptr(),
            libc::S_IFCHR | 0o600,
            number,
        )
    };
    match made {
        0 => Ok(()),
        _ => match io::Error::last_os_error() {
            why if why.kind() == io::ErrorKind::AlreadyExists => Ok(()),
            why => Err(why),
        },
    }
}

/// Has `group` use the port `name`, if it is as the kernel made it.
fn give(root: &Root, name: &str, group: libc::gid_t) -> io::Result<()> {
    let port = root.at(name, libc::O_PATH | libc::O_NOFOLLOW)?;
    let about = port.metadata()?;
    let is_the_kernels = (about.uid(), about.gid(), about.mode() & 0o7777) == (0, 0, 0o600);
    if !is_the_kernels || !about.file_type().is_char_device() {
        return Ok(());
    }
    let port = path_of(&port);
    chown(&port, None, Some(group))?;
    fs::set_permissions(&port, fs::Permissions::from_mode(0o660))
}

/// Has the names lead to the ports `there`, and no other names be there.
fn name_them(root: &Root, class: &Path, there: &BTreeMap<String, libc::dev_t>) -> io::Result<()> {
    let wanted: BTreeMap<String, String> = (there.keys())
        .filter_map(|port| Some((name_of(&class.join(port), port)?, format!("../../{port}"))))
        .collect();
    let folder = match root.at(NAMES, libc::O_PATH | libc::O_DIRECTORY) {
        Err(why) if why.kind() == io::ErrorKind::NotFound && wanted.is_empty() => return Ok(()),
        Err(why) if why.kind() == io::ErrorKind::NotFound => {
            let mut above = root.at("/", libc::O_PATH | libc::O_DIRECTORY)?;
            for part in NAMES.split('/') {
                match fs::create_dir(format!("{}/{part}", path_of(&above))) {
                    Err(why) if why.kind() != io::ErrorKind::AlreadyExists => return Err(why),
                    _ => {}
                }
                above = Root::open(Path::new(&path_of(&above)))?
                    .at(part, libc::O_PATH | libc::O_DIRECTORY)?;
            }
            above
        }
        opened => opened?,
    };
    let folder = PathBuf::from(path_of(&folder));
    let mut had = BTreeMap::new();
    for entry in fs::read_dir(&folder)? {
        let path = entry?.path();
        let target = fs::read_link(&path).unwrap_or_default();
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        if wanted.get(&*name).is_some_and(|to| Path::new(to) == target) {
            had.insert(name.into_owned(), target);
        } else {
            fs::remove_file(&path)?;
        }
    }
    for (name, target) in wanted {
        if !had.contains_key(&name) {
            symlink(target, folder.join(name))?;
        }
    }
    Ok(())
}

/// The name of the adapter that has `port`, whose terminal sysfs has at `at`, as udev makes it.
fn name_of(at: &Path, port: &str) -> Option<String> {
    let at = at.canonicalize().ok()?;
    let said = |folder: &Path, what: &str| {
        let text = fs::read_to_string(folder.join(what)).ok()?;
        Some(plain(text.trim())).filter(|text| !text.is_empty())
    };
    let interface = at
        .ancestors()
        .find_map(|folder| said(folder, "bInterfaceNumber"))?;
    let adapter = at
        .ancestors()
        .find(|folder| folder.join("idVendor").exists())?;
    let or = |what: &str, number: &str| said(adapter, what).or_else(|| said(adapter, number));
    let mut name = format!(
        "usb-{}_{}",
        or("manufacturer", "idVendor")?,
        or("product", "idProduct")?
    );
    if let Some(serial) = said(adapter, "serial") {
        name = format!("{name}_{serial}");
    }
    // Linux's drivers for these may have several ports on an interface, and count them.
    let which = if port.starts_with("ttyUSB") {
        "-port0"
    } else {
        ""
    };
    Some(format!("{name}-if{interface}{which}"))
}

/// `text` with only what udev has in names: blanks are one `_`, and so is each other letter that is not.
fn plain(text: &str) -> String {
    let words: Vec<&str> = text.split_whitespace().collect();
    let keep = |c: char| c.is_ascii_alphanumeric() || "#+-.:=@_".contains(c) || !c.is_ascii();
    words
        .join("_")
        .chars()
        .map(|c| if keep(c) && !c.is_control() { c } else { '_' })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A folder of a test's own, which is gone after it.
    struct Folder(PathBuf);

    impl Folder {
        fn new(name: &str) -> Folder {
            let folder = std::env::temp_dir().join(format!("dsl-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&folder);
            fs::create_dir_all(&folder).unwrap();
            Folder(folder.canonicalize().unwrap())
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    /// The terminal `port` in a made sysfs, of an adapter that says this of itself.
    fn sysfs(at: &Path, port: &str, says: &[(&str, &str)]) {
        let adapter = at.join(format!("devices/of-{port}"));
        let terminal = adapter.join(format!("1:1.0/{port}/tty/{port}"));
        fs::create_dir_all(&terminal).unwrap();
        fs::write(adapter.join("1:1.0/bInterfaceNumber"), "00\n").unwrap();
        for (what, text) in says {
            fs::write(adapter.join(what), format!("{text}\n")).unwrap();
        }
        fs::create_dir_all(at.join("class")).unwrap();
        symlink(terminal, at.join("class").join(port)).unwrap();
    }

    #[test]
    fn x_fr7_only_a_serial_port_of_an_adapter_is_one() {
        for name in ["ttyUSB0", "ttyACM12"] {
            assert!(is_port(name), "{name}");
        }
        for name in ["ttyUSB", "ttyUSBx", "ttyS0", "tty1", "ttyUSB0x", "null"] {
            assert!(!is_port(name), "{name}");
        }
    }

    #[test]
    fn x_fr7_the_group_is_the_distributions_own() {
        let ubuntu = "root:x:0:\nuucp:x:10:\ndialout:x:20:ana\n";
        assert_eq!(group_in(ubuntu), 20);
        assert_eq!(group_in("root:x:0:\nuucp:x:986:\n"), 986);
        assert_eq!(group_in("root:x:0:\ndialout\n"), 0);
    }

    #[test]
    fn x_fr7_an_adapters_name_is_what_udev_makes_of_it() {
        let folder = Folder::new("names");
        let numbers = [("idVendor", "0403"), ("idProduct", "6001")];
        let all = [("product", "FT232R USB UART"), ("serial", "A50285BI")];
        sysfs(&folder.0, "ttyUSB0", &[&numbers[..], &all].concat());
        sysfs(&folder.0, "ttyACM0", &numbers);
        let class = folder.0.join("class");
        let name = |port: &str| name_of(&class.join(port), port);
        let whole = "usb-0403_FT232R_USB_UART_A50285BI-if00-port0";
        assert_eq!(name("ttyUSB0").as_deref(), Some(whole));
        assert_eq!(name("ttyACM0").as_deref(), Some("usb-0403_6001-if00"));
        assert_eq!(name("ttyUSB1"), None);
        assert_eq!(plain("a  b/../c\u{7}"), "a_b_.._c_");
    }

    #[test]
    fn x_fr7_a_name_leads_to_its_port_until_the_adapter_is_taken_out() {
        let folder = Folder::new("links");
        let numbers = [("idVendor", "1a86"), ("idProduct", "7523")];
        sysfs(&folder.0, "ttyUSB3", &numbers);
        let dev = folder.0.join("dev");
        fs::create_dir(&dev).unwrap();
        let root = Root::open(&dev).unwrap();
        let class = folder.0.join("class");
        let there = BTreeMap::from([("ttyUSB3".to_owned(), 0)]);
        let link = dev.join("serial/by-id/usb-1a86_7523-if00-port0");
        // Without a port nothing is made.
        name_them(&root, &class, &BTreeMap::new()).unwrap();
        assert!(!dev.join("serial").exists());
        for _ in 0..2 {
            name_them(&root, &class, &there).unwrap();
            assert_eq!(fs::read_link(&link).unwrap(), Path::new("../../ttyUSB3"));
        }
        name_them(&root, &class, &BTreeMap::new()).unwrap();
        assert!(fs::symlink_metadata(&link).is_err());
    }

    #[test]
    fn x_fr7_a_system_that_leads_the_names_elsewhere_has_nothing_written_there() {
        let folder = Folder::new("astray");
        let numbers = [("idVendor", "1a86"), ("idProduct", "7523")];
        sysfs(&folder.0, "ttyUSB3", &numbers);
        let (dev, other) = (folder.0.join("dev"), folder.0.join("other"));
        fs::create_dir_all(&dev).unwrap();
        fs::create_dir_all(&other).unwrap();
        symlink(&other, dev.join("serial")).unwrap();
        let root = Root::open(&dev).unwrap();
        let there = BTreeMap::from([("ttyUSB3".to_owned(), 0)]);
        assert!(name_them(&root, &folder.0.join("class"), &there).is_err());
        assert_eq!(fs::read_dir(&other).unwrap().count(), 0);
    }

    #[test]
    fn x_fr7_a_port_that_comes_is_heard_of() {
        let folder = Folder::new("news");
        let mut terminals = Terminals {
            news: Some(watch(&folder.0).unwrap()),
            ..Terminals::default()
        };
        fs::write(folder.0.join("loop7"), "").unwrap();
        terminals.heard();
        assert!(!terminals.again && !terminals.any);
        fs::write(folder.0.join("ttyUSB0"), "").unwrap();
        terminals.heard();
        assert!(terminals.again && terminals.any);
    }
}
