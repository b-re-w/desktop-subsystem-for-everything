//! Disks on Linux.
//!
//! A device is opened with `O_EXCL`, which the host's kernel refuses while a file system, a swap area or
//! another device made of it (LVM, RAID, dm-crypt) has it or a partition of it. Where the user may not open
//! it, UDisks opens it for the user once polkit let them.

use std::collections::{BTreeSet, HashMap};
use std::fs::{self, File, OpenOptions};
use std::io::{Error, ErrorKind, Read, Result, Seek, SeekFrom};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::fs::{FileExt, FileTypeExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

use dsx_base::dbus::open_disk;

use super::{Held, OfHost};
use crate::disk_table::{About, GptPart, Layout, MbrPart};

const BLOCKS: &str = "/sys/class/block";

pub(super) fn device(name: &str) -> Option<String> {
    let path = fs::canonicalize(name).ok()?;
    let is_one = fs::metadata(&path).is_ok_and(|about| about.file_type().is_block_device());
    is_one.then(|| path.display().to_string())
}

/// Locks the open file for as long as it is open, against other programs that lock it: another DSL, and
/// `losetup` or qemu. Linux keeps no others from it.
fn lock(file: &File, written: bool) -> Result<()> {
    let how = if written {
        libc::LOCK_EX
    } else {
        libc::LOCK_SH
    };
    // SAFETY: an open file.
    match unsafe { libc::flock(file.as_raw_fd(), how | libc::LOCK_NB) } {
        0 => Ok(()),
        _ => Err(match Error::last_os_error() {
            why if why.kind() == ErrorKind::WouldBlock => {
                Error::new(ErrorKind::ResourceBusy, "another program uses it")
            }
            why => why,
        }),
    }
}

pub(super) fn open_image(path: &Path, written: bool) -> Result<File> {
    let open = |flags| {
        let mut how = OpenOptions::new();
        how.read(true).write(written);
        // A pipe would otherwise wait for its other end.
        how.custom_flags(flags | libc::O_NONBLOCK).open(path)
    };
    // Past the host's cache where its file system takes the sectors that the disk has. What the guest reads
    // is in memory once then.
    #[repr(align(4096))]
    struct Sector([u8; crate::disk_image::SECTOR as usize]);
    let mut first = Sector([0; crate::disk_image::SECTOR as usize]);
    let file = match open(libc::O_DIRECT) {
        Ok(file) if file.read_at(&mut first.0, 0).is_ok() => file,
        _ => open(0)?,
    };
    if !file.metadata()?.is_file() {
        return Err(ErrorKind::InvalidInput.into());
    }
    lock(&file, written)?;
    Ok(file)
}

/// The devices below `name` in the kernel's list that it is made of, down to the disks.
fn made_of(name: &str, all: &mut BTreeSet<String>) {
    if !all.insert(name.to_owned()) {
        return;
    }
    let place = Path::new(BLOCKS).join(name);
    for below in fs::read_dir(place.join("slaves"))
        .into_iter()
        .flatten()
        .flatten()
    {
        made_of(&below.file_name().to_string_lossy(), all);
    }
    // The folder of a partition is in that of its disk.
    if place.join("partition").exists() {
        let disk = fs::canonicalize(&place).ok();
        let disk = disk
            .as_deref()
            .and_then(Path::parent)
            .and_then(Path::file_name);
        if let Some(disk) = disk {
            made_of(&disk.to_string_lossy(), all);
        }
    }
}

/// The devices that are mounted, each with where: what the kernel calls it, by its number or its path.
fn mounted() -> Result<Vec<(String, String)>> {
    let mounts = fs::read_to_string("/proc/self/mountinfo")?;
    let name = |path: PathBuf| Some(path.file_name()?.to_str()?.to_owned());
    let one = |line: &str| {
        let mut words = line.split(' ').skip(2);
        let number = words.next()?;
        let place = words.nth(1)?.to_owned();
        let by_number = fs::canonicalize(format!("/sys/dev/block/{number}"));
        // Btrfs has a number of its own, and says the device's path.
        let source = line
            .split_once(" - ")
            .and_then(|(_, rest)| rest.split(' ').nth(1));
        let by_path = || fs::canonicalize(source.filter(|path| path.starts_with("/dev/"))?).ok();
        Some((by_number.ok().or_else(by_path).and_then(name)?, place))
    };
    Ok(mounts.lines().filter_map(one).collect())
}

/// Where the host's own files are.
const OWN: [&str; 6] = ["/", "/usr", "/var", "/boot", "/boot/efi", "/efi"];

/// All that the host itself is on.
fn own() -> Result<BTreeSet<String>> {
    let mut all = BTreeSet::new();
    for (name, _) in mounted()?
        .iter()
        .filter(|(_, at)| OWN.contains(&at.as_str()))
    {
        made_of(name, &mut all);
    }
    Ok(all)
}

#[cfg(test)]
pub(super) fn own_disks() -> Result<Vec<String>> {
    // A computer in a container is on no device.
    Ok(own()?.iter().map(|name| format!("/dev/{name}")).collect())
}

/// Why no guest is given the disk `name`, whoever asks: the host itself is on it, or a file system of it is
/// mounted. This takes no rights.
pub fn check(name: &str) -> std::result::Result<(), String> {
    let said = |why: Error| format!("{name}: {why}");
    let own_name = Path::new(name).file_name().unwrap_or_default();
    let own_name = own_name.to_string_lossy();
    let own = own().map_err(said)?;
    // A partition of the disk that the host is on is no other disk.
    let mut wanted = BTreeSet::new();
    made_of(&own_name, &mut wanted);
    if wanted.iter().any(|name| own.contains(name)) {
        return Err(format!(
            "{name}: it is the disk that this computer runs from, which no guest is given"
        ));
    }
    for (used, at) in mounted().map_err(said)? {
        let mut all = BTreeSet::new();
        made_of(&used, &mut all);
        if all.contains(own_name.as_ref()) {
            return Err(format!("{name}: it is in use at {at}; unmount it first"));
        }
    }
    Ok(())
}

/// Opens the disk `name` for this program alone, or says why not. The desktop asks the user for an
/// administrator's rights where the user has not the right to open it.
pub fn open_device(name: &str) -> std::result::Result<Held, String> {
    check(name)?;
    let said = |why: Error| match why.raw_os_error() {
        Some(libc::EBUSY) => format!("{name}: this computer uses it, or a partition of it"),
        _ => format!("{name}: {why}"),
    };
    let flags = libc::O_EXCL | libc::O_DIRECT;
    let open = |written| {
        let mut how = OpenOptions::new();
        how.read(true).write(written).custom_flags(flags).open(name)
    };
    let mut disk = match open(true) {
        Err(why) if why.raw_os_error() == Some(libc::EACCES) => {
            let device = name.rsplit('/').next().unwrap_or_default();
            open_disk(device, "rw", flags | libc::O_CLOEXEC)
                .map_err(|why| format!("{name}: {why}"))?
        }
        // A card whose switch says that it is only read.
        Err(why) if why.raw_os_error() == Some(libc::EROFS) => open(false).map_err(said)?,
        opened => opened.map_err(said)?,
    };
    let size = disk.seek(SeekFrom::End(0)).map_err(said)?;
    let sector = number(&disk, BLKSSZGET).map_err(said)?;
    let only_read = number(&disk, BLKROGET).map_err(said)?;
    // The first sector is read once here, so that a disk that does not answer is heard of now.
    disk.seek(SeekFrom::Start(0)).map_err(said)?;
    #[repr(align(4096))]
    struct First([u8; 4096]);
    disk.read_exact(&mut First([0; 4096]).0).map_err(said)?;
    Ok(Held {
        disk,
        size,
        sector: sector as u64,
        written: only_read == 0,
        shared: false,
        kept: Vec::new(),
    })
}

/// Opens the disk `name` so that it can be read and not written, whoever has it then. The computer goes on
/// using it. The desktop asks the user for an administrator's rights where the user has not the right.
pub fn open_to_read(name: &str) -> std::result::Result<Held, String> {
    let said = |why: Error| format!("{name}: {why}");
    let flags = libc::O_DIRECT;
    let mut how = OpenOptions::new();
    let mut disk = match how.read(true).custom_flags(flags).open(name) {
        Err(why) if why.raw_os_error() == Some(libc::EACCES) => {
            let device = name.rsplit('/').next().unwrap_or_default();
            open_disk(device, "r", flags | libc::O_CLOEXEC)
                .map_err(|why| format!("{name}: {why}"))?
        }
        opened => opened.map_err(said)?,
    };
    Ok(Held {
        size: disk.seek(SeekFrom::End(0)).map_err(said)?,
        sector: number(&disk, BLKSSZGET).map_err(said)? as u64,
        disk,
        written: false,
        shared: true,
        kept: Vec::new(),
    })
}

/// Whether this computer tells its users how its disks are divided.
pub fn sees_disks() -> bool {
    true
}

/// What udev found on the device whose folder in `/sys` is `place`, which every user may read.
fn found(place: &Path) -> HashMap<String, String> {
    let number = fs::read_to_string(place.join("dev")).unwrap_or_default();
    let text = fs::read_to_string(format!("/run/udev/data/b{}", number.trim()));
    found_in(&text.unwrap_or_default())
}

fn found_in(text: &str) -> HashMap<String, String> {
    let words = text.lines().filter_map(|line| line.strip_prefix("E:"));
    let words = words.filter_map(|line| line.split_once('='));
    words
        .map(|(name, value)| (name.to_owned(), value.to_owned()))
        .collect()
}

/// A GUID as a disk has it, from its text.
fn guid(text: &str) -> Option<[u8; 16]> {
    let digits: String = text.chars().filter(|letter| *letter != '-').collect();
    let number = u128::from_str_radix(&digits, 16).ok()?;
    let mut bytes = (digits.len() == 32).then(|| number.to_be_bytes())?;
    bytes[..4].reverse();
    bytes[4..6].reverse();
    bytes[6..8].reverse();
    Some(bytes)
}

/// A name as udev writes it, where a byte that could mean something else is `\\x20`.
fn named(text: &str) -> [u16; 36] {
    let (mut bytes, mut rest) = (Vec::new(), text.as_bytes());
    while let Some((&first, after)) = rest.split_first() {
        let code = rest.strip_prefix(b"\\x").and_then(|code| code.get(..2));
        let code = code.and_then(|code| std::str::from_utf8(code).ok());
        let byte = code.and_then(|code| u8::from_str_radix(code, 16).ok());
        bytes.push(byte.unwrap_or(first));
        rest = if byte.is_some() { &rest[4..] } else { after };
    }
    let mut name = [0; 36];
    let units: Vec<u16> = String::from_utf8_lossy(&bytes).encode_utf16().collect();
    (name.iter_mut().zip(units)).for_each(|(to, unit)| *to = unit);
    name
}

/// A number as it is written in `/sys` and by udev, which has some with `0x`.
fn of_text(text: &str) -> Option<u64> {
    match text.trim().strip_prefix("0x") {
        Some(digits) => u64::from_str_radix(digits, 16).ok(),
        None => text.trim().parse().ok(),
    }
}

/// A partition, as `/sys` and udev tell of it.
struct Part {
    number: u32,
    start: u64,
    length: u64,
    found: HashMap<String, String>,
}

/// What udev and the kernel say of how a disk is divided.
fn layout(disk: &HashMap<String, String>, mut parts: Vec<Part>) -> Layout {
    let word = |of: &HashMap<String, String>, name: &str| of.get(name).cloned().unwrap_or_default();
    parts.sort_by_key(|part| part.number);
    match word(disk, "ID_PART_TABLE_TYPE").as_str() {
        "gpt" => {
            let part = |part: &Part| GptPart {
                number: part.number,
                start: part.start,
                length: part.length,
                kind: guid(&word(&part.found, "ID_PART_ENTRY_TYPE")).unwrap_or_default(),
                id: guid(&word(&part.found, "ID_PART_ENTRY_UUID")).unwrap_or_default(),
                attributes: of_text(&word(&part.found, "ID_PART_ENTRY_FLAGS")).unwrap_or(0),
                name: named(&word(&part.found, "ID_PART_ENTRY_NAME")),
            };
            Layout::Gpt {
                id: guid(&word(disk, "ID_PART_TABLE_UUID")).unwrap_or_default(),
                usable: 0..0,
                most: 128,
                parts: parts.iter().map(part).collect(),
            }
        }
        "dos" => {
            let part = |part: &Part| MbrPart {
                start: part.start,
                length: part.length,
                kind: of_text(&word(&part.found, "ID_PART_ENTRY_TYPE")).unwrap_or(0x83) as u8,
                is_active: of_text(&word(&part.found, "ID_PART_ENTRY_FLAGS")) == Some(0x80),
            };
            let first = std::array::from_fn(|at| {
                let one = parts.iter().find(|part| part.number as usize == at + 1);
                one.map(part)
            });
            let others: Vec<_> = (parts.iter().filter(|part| part.number > 4))
                .map(part)
                .collect();
            let signature = word(disk, "ID_PART_TABLE_UUID");
            let signature = u32::from_str_radix(&signature, 16).unwrap_or(0);
            Layout::mbr(signature, first, &others)
        }
        _ => Layout::None,
    }
}

/// Every disk there is, and how each is divided. This takes no rights: no device is opened.
pub fn all() -> Result<Vec<OfHost>> {
    // The kernel counts in these, whatever the disk's own are.
    const COUNTED: u64 = 512;
    let of = |place: &Path, name: &str| of_text(&fs::read_to_string(place.join(name)).ok()?);
    let one = |entry: fs::DirEntry| -> Option<OfHost> {
        let (place, name) = (entry.path(), entry.file_name().into_string().ok()?);
        // What is no device of the computer's is made of others, and a drive for discs is no disk.
        let is_disk = place.join("device").exists() && !name.starts_with("sr");
        let size = of(&place, "size").filter(|size| is_disk && *size > 0)? * COUNTED;
        let disk = found(&place);
        let part = |entry: fs::DirEntry| -> Option<Part> {
            let place = entry.path();
            let number = of(&place, "partition")?;
            let found = found(&place);
            // The kernel says of an extended one that it is two sectors long, and udev how long it is.
            let told = |name: &str| found.get(name).and_then(|text| of_text(text));
            let start = told("ID_PART_ENTRY_OFFSET").or_else(|| of(&place, "start"))?;
            let length = told("ID_PART_ENTRY_SIZE").or_else(|| of(&place, "size"))?;
            Some(Part {
                number: number as u32,
                start: start * COUNTED,
                length: length * COUNTED,
                found,
            })
        };
        let parts = fs::read_dir(&place).ok()?.flatten().filter_map(part);
        let parts: Vec<Part> = parts.collect();
        // The kernel counts every disk that ever came.
        let count = of(&place, "diskseq").unwrap_or(0);
        Some(OfHost {
            place: format!("{name} {count}"),
            name: format!("/dev/{}", name.replace('!', "/")),
            about: About {
                size,
                sector: of(&place, "queue/logical_block_size")?,
                layout: layout(&disk, parts),
            },
        })
    };
    let all = fs::read_dir("/sys/block")?.flatten().filter_map(one);
    let mut all: Vec<OfHost> = all.collect();
    all.sort_by(|one, other| {
        let key = |disk: &OfHost| (disk.name.len(), disk.name.clone());
        key(one).cmp(&key(other))
    });
    Ok(all)
}

/// Tells when a disk or a partition came or went, until it is dropped.
pub struct Watch {
    /// The thread ends once this is closed.
    _ends: OwnedFd,
}

/// Has `tell` called whenever a disk or a partition of this computer came or went, on a thread that sleeps
/// until then. What udev found of it is there by then.
pub fn watch(tell: impl Fn() + Send + Sync + 'static) -> Result<Watch> {
    let kind = libc::SOCK_DGRAM | libc::SOCK_CLOEXEC;
    // SAFETY: plain values; the descriptor it gives is this caller's alone.
    let news = unsafe {
        let made = libc::socket(libc::AF_NETLINK, kind, libc::NETLINK_KOBJECT_UEVENT);
        if made < 0 {
            return Err(Error::last_os_error());
        }
        OwnedFd::from_raw_fd(made)
    };
    // SAFETY: plain data, for which zero is the start.
    let mut own: libc::sockaddr_nl = unsafe { std::mem::zeroed() };
    own.nl_family = libc::AF_NETLINK as libc::sa_family_t;
    // What udev says once it is done with what the kernel said.
    own.nl_groups = 2;
    // SAFETY: an open socket and an address of the size given.
    let bound = unsafe {
        libc::bind(
            news.as_raw_fd(),
            (&raw const own).cast(),
            size_of_val(&own) as libc::socklen_t,
        )
    };
    if bound != 0 {
        return Err(Error::last_os_error());
    }
    let (ends, ended) = std::os::unix::net::UnixStream::pair()?;
    let wait = move || loop {
        let one = |fd| libc::pollfd {
            fd,
            events: libc::POLLIN,
            revents: 0,
        };
        let mut waits = [one(news.as_raw_fd()), one(ended.as_raw_fd())];
        // SAFETY: two open descriptors in a list of two.
        let came = unsafe { libc::poll(waits.as_mut_ptr(), 2, -1) };
        if came < 0 && Error::last_os_error().kind() == ErrorKind::Interrupted {
            continue;
        }
        if came < 0 || waits[1].revents != 0 {
            return;
        }
        let mut bytes = [0u8; 8192];
        // SAFETY: an open socket, and room of the length given.
        let length = unsafe {
            libc::recv(
                news.as_raw_fd(),
                bytes.as_mut_ptr().cast(),
                bytes.len(),
                libc::MSG_DONTWAIT,
            )
        };
        let is_of_disk = match usize::try_from(length) {
            Ok(length) => bytes[..length]
                .split(|byte| *byte == 0)
                .any(|word| word == b"SUBSYSTEM=block"),
            // Some of it was lost, and may have been of a disk.
            Err(_) => Error::last_os_error().raw_os_error() == Some(libc::ENOBUFS),
        };
        if is_of_disk {
            tell();
        }
    };
    (std::thread::Builder::new().name("host disks".into())).spawn(wait)?;
    Ok(Watch { _ends: ends.into() })
}

/// `linux/fs.h`: the size of a disk's sectors, and whether it is only read.
const BLKSSZGET: libc::c_ulong = 0x1268;
const BLKROGET: libc::c_ulong = 0x125e;

fn number(disk: &File, what: libc::c_ulong) -> Result<libc::c_int> {
    let mut number: libc::c_int = 0;
    // SAFETY: an open device, and a number that the call writes.
    match unsafe { libc::ioctl(disk.as_raw_fd(), what as _, &mut number) } {
        0 => Ok(number),
        _ => Err(Error::last_os_error()),
    }
}

/// The kernel looks at the partitions again as the last who had the device open to write closes it.
pub(super) fn let_go(_disk: &File) {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn l_fr16_what_udev_found_says_how_a_disk_is_divided() {
        let disk = "S:disk/by-id/x\nE:ID_PART_TABLE_TYPE=gpt\n\
                    E:ID_PART_TABLE_UUID=00112233-4455-6677-8899-aabbccddeeff\n";
        let found = found_in(
            "E:ID_PART_ENTRY_TYPE=c12a7328-f81f-11d2-ba4b-00a0c93ec93b\n\
             E:ID_PART_ENTRY_NAME=EFI\\x20part\nE:ID_PART_ENTRY_FLAGS=0x8000000000000000\n",
        );
        let part = Part {
            number: 1,
            start: 1 << 20,
            length: 1 << 20,
            found,
        };
        let Layout::Gpt { id, parts, .. } = layout(&found_in(disk), vec![part]) else {
            panic!("it is no GPT");
        };
        assert_eq!(id[..8], [0x33, 0x22, 0x11, 0, 0x55, 0x44, 0x77, 0x66]);
        assert_eq!(id[8..10], [0x88, 0x99]);
        assert_eq!(parts[0].attributes, 1 << 63);
        assert_eq!(parts[0].kind[..4], [0x28, 0x73, 0x2a, 0xc1]);
        let name = String::from_utf16_lossy(&parts[0].name);
        assert_eq!(name.trim_end_matches('\0'), "EFI part");

        let disk = found_in("E:ID_PART_TABLE_TYPE=dos\nE:ID_PART_TABLE_UUID=deadbeef\n");
        let part = |number, kind: &str| Part {
            number,
            start: u64::from(number) << 20,
            length: 1 << 20,
            found: found_in(&format!(
                "E:ID_PART_ENTRY_TYPE={kind}\nE:ID_PART_ENTRY_FLAGS=0x80\n"
            )),
        };
        let parts = vec![part(5, "0x83"), part(1, "0x7"), part(4, "0x5")];
        let Layout::Mbr { signature, tables } = layout(&disk, parts) else {
            panic!("it is no MBR");
        };
        assert_eq!((signature, tables.len()), (0xdead_beef, 2));
        let first = tables[0][0].unwrap();
        assert!(first.kind == 7 && first.is_active && tables[0][1].is_none());
        assert_eq!(tables[1][0].unwrap().kind, 0x83);
        assert_eq!(layout(&HashMap::new(), Vec::new()), Layout::None);
    }
}
