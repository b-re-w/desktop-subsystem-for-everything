//! Where all that a distribution and its user write is: the kernel's `hosted_data` file system, which
//! has what each file holds in a file of its own in a folder of the host's, and the names, owners and
//! attributes in a small ext4. That ext4 comes empty from the host, and the distribution's own `mke2fs`
//! makes it at the first start.
//!
//! A distribution of DSL's first builds has all of it in one ext4 instead, the old disk. Its files are
//! copied once, at a start, and the old disk is only read. The distribution has either all of the
//! copy or the old disk as it was: the copy counts from when its folder gets its name, and a copy that
//! did not get so far is thrown away before the old disk is written again. The host deletes the old
//! disk at a later start, once a file in its folder says that the copy is there.

use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use dsl_base_protocol::files::{LIMIT_IS, LIMIT_LINK, LIMIT_NONE};
use dsx_transport::host_link;

use crate::carry;
use crate::services;
use crate::sys::{self, c_path, fail, mount};

/// The disks of a distribution are these and its id: the ext4 with the names, and the old one.
const NAMES_DISK: &str = "/dev/data-";
const OLD_DISK: &str = "/dev/old-";

/// The host's folder that a distribution's data is in is this and the distribution's id.
const HOST_FOLDER: &str = "data-";
/// What the files hold, and the file that says that the old disk was copied, in that folder.
const CONTENTS: &str = "contents";
const CARRIED: &str = "carried";
/// What an imported distribution's user had turned on, which only the host's import writes there.
const TURNED_ON: &str = "turned-on";

/// The folder of what the distribution's programs wrote. Others beside it are DSL's own.
pub const FILES: &str = "files";
/// When each job last started ([`crate::jobs`]).
const JOBS: &str = "jobs";
/// Where the copy is made.
const CARRYING: &str = "carrying";

/// What is deleted goes back to the host. The kernel would fill the tables of every inode the disk
/// may ever have, gigabytes that nobody reads, so it is told not to.
const EXT4: &str = "discard,noinit_itable";
const FLAGS: libc::c_ulong = libc::MS_NODEV | libc::MS_NOATIME;

/// Mounts the user's files of the distribution `id` at `data`. `place` is the folder of its file
/// systems, and `system` its publisher's user space.
pub fn mount_at(data: &Path, id: &str, place: &Path, system: &Path) -> io::Result<()> {
    let user = User {
        id,
        data,
        place,
        system,
    };
    let old = format!("{OLD_DISK}{id}");
    if !Path::new(&old).exists() {
        return user.mount_files();
    }
    match user.mount_carried(&old)? {
        Ok(()) => Ok(()),
        Err(why) => {
            eprintln!("dsl-init: {id} keeps its files on their old disk: {why}");
            mount(&old, data, "ext4", FLAGS, EXT4)
        }
    }
}

struct User<'a> {
    id: &'a str,
    data: &'a Path,
    place: &'a Path,
    system: &'a Path,
}

impl User<'_> {
    fn disk(&self) -> String {
        format!("{NAMES_DISK}{}", self.id)
    }

    /// Mounts the files at their new places, which may have none yet.
    fn mount_files(&self) -> io::Result<()> {
        let (disk, names) = (self.disk(), self.place.join("names"));
        if is_blank(&disk)? {
            format(&disk, self.system)?;
        }
        mount(&disk, &names, "ext4", FLAGS, EXT4)?;
        // The host's files hold what the guest's do and nothing else, and so there is one cache of them.
        let mut contents = format!("contents={HOST_FOLDER}{}/{CONTENTS},plain", self.id);
        if let Some((limit, used)) = limit(self.id)? {
            contents += &format!(",limit={limit},used={used}");
        }
        let source = names.to_string_lossy();
        let mounted = mount(&source, self.data, "hosted_data", FLAGS, &contents);
        // That has a mount of its own of the ext4, which nobody else has a use for.
        sys::unmount(&names);
        mounted
    }

    /// As [`User::mount_files`], for a distribution with an old disk, whose files are copied unless
    /// they were. The inner error says why the old disk is to be used on, and then nothing is
    /// mounted and no copy is left. The outer one is a doubt which of the two has the user's files.
    fn mount_carried(&self, old: &str) -> io::Result<io::Result<()>> {
        let is_new = is_blank(&self.disk())?;
        match self.mount_files() {
            Err(why) if is_new => return Ok(Err(why)),
            mounted => mounted?,
        }
        if !self.data.join(FILES).exists() {
            if self.data.join(CARRYING).exists() {
                // A start that was cut off in the middle.
                self.start_over()?;
                self.mount_files()?;
            }
            if let Err(why) = self.carry(old) {
                self.start_over()?;
                return Ok(Err(why));
            }
        }
        if let Err(why) = self.say_carried() {
            // The old disk stays, and the next start says it again.
            eprintln!("dsl-init: the old disk of {} stays: {why}", self.id);
        }
        Ok(Ok(()))
    }

    /// Copies the files of the old disk.
    fn carry(&self, old: &str) -> io::Result<()> {
        let carrying = self.data.join(CARRYING);
        fs::create_dir(&carrying)?;
        if is_blank(old)? {
            fs::create_dir(carrying.join(FILES))?;
        } else {
            let from = self.place.join("old");
            mount(old, &from, "ext4", FLAGS | libc::MS_RDONLY, "")?;
            let copied = self.copy(&from, &carrying);
            sys::unmount(&from);
            copied?;
        }
        // All of it is on the host's disk before it has its name, which is what makes it count.
        sync(self.data)?;
        if carrying.join(JOBS).exists() {
            fs::rename(carrying.join(JOBS), self.data.join(JOBS))?;
        }
        fs::rename(carrying.join(FILES), self.data.join(FILES))?;
        fs::remove_dir(&carrying)?;
        sync(self.data)?;
        // The kernel would keep what it knows of every file that was copied.
        if let Err(why) = fs::write("/proc/sys/vm/drop_caches", "3") {
            eprintln!("dsl-init: the kernel keeps what it read: {why}");
        }
        println!("dsl-init: {} has its files at their new place", self.id);
        Ok(())
    }

    fn copy(&self, from: &Path, carrying: &Path) -> io::Result<()> {
        let ((all, left), (_, room)) = (space(from)?, space(self.data)?);
        let needed = all.saturating_sub(left);
        // The names take room too.
        if room < needed + needed / 20 {
            let why = format!(
                "a copy of its files takes {} MiB, and {} MiB are free",
                needed >> 20,
                room >> 20
            );
            return Err(io::Error::new(io::ErrorKind::StorageFull, why));
        }
        println!("dsl-init: copying {} MiB of {}", needed >> 20, self.id);
        for name in [JOBS, FILES] {
            if from.join(name).exists() {
                carry::copy(
                    &from.join(name),
                    &carrying.join(name),
                    &carrying.join("links"),
                )?;
            } else if name == FILES {
                fs::create_dir(carrying.join(name))?;
            }
        }
        Ok(())
    }

    /// Throws away what is at the new places. Nothing of the user's is there alone.
    fn start_over(&self) -> io::Result<()> {
        sys::unmount(self.data);
        let emptied = in_host_folder(self.id, self.place, |folder| {
            fs::remove_dir_all(folder.join(CONTENTS))?;
            fs::create_dir(folder.join(CONTENTS))
        });
        if let Err(why) = emptied {
            // They go as the numbers of new files come to them.
            eprintln!(
                "dsl-init: some of what was copied for {} stays: {why}",
                self.id
            );
        }
        format(&self.disk(), self.system)
    }

    /// Tells the host that it may delete the old disk.
    fn say_carried(&self) -> io::Result<()> {
        in_host_folder(self.id, self.place, |folder| {
            fs::File::create(folder.join(CARRIED))?.sync_all()
        })
    }
}

/// The most that the files of the distribution `id` may take, when the user set a limit, and what they
/// take now, as the host counts it. Nothing writes to them until they are mounted.
fn limit(id: &str) -> io::Result<Option<(u64, u64)>> {
    // Whoever exports a distribution writes nothing to it, and gives no such link.
    let Some(link) = host_link::link(LIMIT_LINK)? else {
        return Ok(None);
    };
    let failed = |why: String| io::Error::other(format!("the limit of {id}: {why}"));
    let mut host = host_link::framed(link);
    let told = host
        .send(id.as_bytes())
        .and_then(|()| host.recv(None))
        .map_err(|why| failed(why.to_string()))?;
    let text = String::from_utf8_lossy(told.get(1..).unwrap_or_default()).into_owned();
    let numbers = |text: &str| {
        let (limit, used) = text.split_once(' ')?;
        Some((limit.parse().ok()?, used.parse().ok()?))
    };
    match told.first() {
        Some(&LIMIT_NONE) => Ok(None),
        Some(&LIMIT_IS) => numbers(&text).ok_or_else(|| failed(text)).map(Some),
        _ => Err(failed(text)),
    }
}

/// Makes the services that the user of an imported distribution had turned on the user's again, once.
/// `place` is the folder of the distribution's file systems, and `place_of` gives where a path of the
/// distribution is among the user's files, with the folders it is in.
pub fn turn_on(
    id: &str,
    place: &Path,
    place_of: impl Fn(&str) -> io::Result<PathBuf>,
) -> io::Result<()> {
    in_host_folder(id, place, |folder| {
        let list = folder.join(TURNED_ON);
        let text = match fs::read_to_string(&list) {
            Err(why) if why.kind() == io::ErrorKind::NotFound => return Ok(()),
            text => text?,
        };
        for line in text.lines() {
            let Some((path, target)) = line.split_once('\t') else {
                continue;
            };
            // The list is of the tarball, which anybody may have written.
            if !services::turns_on(Path::new(path)) {
                continue;
            }
            let file = place_of(path)?;
            if fs::symlink_metadata(&file).is_ok() {
                continue;
            }
            match target {
                "" => fs::write(&file, "")?,
                target => std::os::unix::fs::symlink(target, &file)?,
            }
        }
        fs::remove_file(&list)
    })
}

/// Does something in the host's folder of the data of the distribution `id`.
fn in_host_folder(
    id: &str,
    place: &Path,
    what: impl FnOnce(&Path) -> io::Result<()>,
) -> io::Result<()> {
    let folder = place.join("host");
    let flags = libc::MS_NOSUID | libc::MS_NODEV | libc::MS_NOEXEC;
    mount(&format!("{HOST_FOLDER}{id}"), &folder, "hosted", flags, "")?;
    let done = what(&folder);
    sys::unmount(&folder);
    done
}

/// How much a file system holds at most, and how much of that is free, in bytes.
fn space(at: &Path) -> io::Result<(u64, u64)> {
    // SAFETY: plain data, for which all zeros is a value.
    let mut about: libc::statvfs = unsafe { std::mem::zeroed() };
    // SAFETY: a NUL-terminated path, and room for the answer.
    if unsafe { libc::statvfs(c_path(at).as_ptr(), &mut about) } != 0 {
        return Err(fail(&format!("the room of {}", at.display())));
    }
    let bytes = |blocks| blocks * about.f_frsize;
    Ok((bytes(about.f_blocks), bytes(about.f_bavail)))
}

/// Has all that was written to the file system `at` is in on the host's disk.
fn sync(at: &Path) -> io::Result<()> {
    use std::os::fd::AsRawFd;

    let folder = fs::File::open(at)?;
    // SAFETY: an open descriptor.
    match unsafe { libc::syncfs(folder.as_raw_fd()) } {
        0 => Ok(()),
        _ => Err(fail("writing the files to the disk")),
    }
}

/// Whether nothing was ever written on the disk. One that holds something else than ext4 is
/// refused, so nothing of the user's is ever written over.
fn is_blank(disk: &str) -> io::Result<bool> {
    let mut start = [0; 64 << 10];
    fs::File::open(disk)?.read_exact(&mut start)?;
    if start[1024 + 56..1024 + 58] == [0x53, 0xef] {
        return Ok(false);
    }
    if start.iter().all(|byte| *byte == 0) {
        return Ok(true);
    }
    let why = format!("{disk} holds something that is not DSL's");
    Err(io::Error::new(io::ErrorKind::InvalidData, why))
}

/// Makes the ext4 on `disk` with the distribution's own `mke2fs`.
fn format(disk: &str, system: &Path) -> io::Result<()> {
    let pid = sys::fork()?;
    if pid == 0 {
        // SAFETY: changes this new process alone.
        let own = match unsafe { libc::unshare(libc::CLONE_NEWNS) } {
            0 => Ok(()),
            _ => Err(fail("a namespace of mounts")),
        };
        let private = libc::MS_REC | libc::MS_PRIVATE;
        let made = own
            .and_then(|()| mount("none", Path::new("/"), "", private, ""))
            .and_then(|()| mount("/dev", &system.join("dev"), "", libc::MS_BIND, ""))
            .and_then(|()| mount("proc", &system.join("proc"), "proc", 0, ""))
            .and_then(|()| std::env::set_current_dir(system))
            .and_then(|()| sys::chroot_here());
        let error = match made {
            Ok(()) => sys::exec(
                &[
                    "/sbin/mke2fs",
                    "-F",
                    "-q",
                    "-t",
                    "ext4",
                    // Every block may be a file's inode, as no file has its contents here. Nothing is
                    // kept back for root, and the journal stays small.
                    "-i",
                    "4096",
                    "-m",
                    "0",
                    "-J",
                    "size=64",
                    "-E",
                    "lazy_itable_init=1,lazy_journal_init=1,nodiscard",
                    disk,
                ]
                .map(str::to_owned),
                &["PATH=/usr/sbin:/usr/bin:/sbin:/bin"],
            ),
            Err(error) => error,
        };
        sys::say(&format!("dsl-init: {error}"));
        sys::end(1);
    }
    match sys::wait(pid)? {
        0 => Ok(()),
        status => Err(io::Error::other(format!(
            "mke2fs made no file system on {disk} ({status:#x})"
        ))),
    }
}
