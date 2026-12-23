//! The host's folders and drives in a distribution: each a mount of the host's own folder, so
//! there is no copy and nothing to bring up to date.
//!
//! What the guest says of such a file (whose it is, its mode, its extended attributes) is kept by
//! the guest's kernel on the distribution's own disk, below [`RECORDS`]. The distribution's
//! programs see an empty folder there.

use std::ffi::CString;
use std::fs::Permissions;
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{chown, PermissionsExt};
use std::path::Path;

use dsl_integration_protocol::shares::{Place, Seen, DRIVES};

use crate::root::{path_of, Root};
use crate::user;

/// Where the kernel keeps what the guest says of the host's files, a folder for each mount.
const RECORDS: &str = "var/lib/dsl/files";

/// Mounts what `words` of the kernel's command line give the distribution `id`, whose disk is
/// mounted at `root`. Called in the distribution's own namespace of mounts, before its first
/// program. One that cannot be mounted is said and left out: the distribution starts without it.
pub fn mount_all(root: &Path, id: &str, words: &str) {
    let seen: Vec<Seen> = words
        .split_whitespace()
        .filter_map(Seen::parse)
        .filter(|seen| seen.distribution() == id)
        .collect();
    if seen.is_empty() {
        return;
    }
    if let Err(error) = prepare(root) {
        eprintln!("dsl-init: {id} has nowhere to keep whose the host's files are: {error}");
        return;
    }
    for one in &seen {
        if let Err(error) = mount(root, one) {
            eprintln!("dsl-init: {id} does not see {one:?}: {error}");
        }
    }
    // The mounts have the folder already; whoever is root in the distribution gets an empty one.
    let hidden = root.join(RECORDS);
    let flags = libc::MS_NOSUID | libc::MS_NODEV | libc::MS_NOEXEC | libc::MS_RDONLY;
    if let Err(error) = mount_at("none", &hidden, "tmpfs", flags, "size=0,mode=0700") {
        eprintln!("dsl-init: {} is open to {id}: {error}", hidden.display());
    }
}

fn prepare(root: &Path) -> io::Result<()> {
    let records = root.join(RECORDS);
    std::fs::create_dir_all(&records)?;
    std::fs::set_permissions(&records, Permissions::from_mode(0o700))
}

fn mount(root: &Path, seen: &Seen) -> io::Result<()> {
    let tree = Root::open(root)?;
    let user = user::find(&tree);
    let (folder, at) = match seen {
        Seen::Drives { .. } => (DRIVES, "/mnt".to_owned()),
        Seen::Folder { folder, place, .. } => {
            let name = match place {
                Place::Standard(name) => user::standard_folder(&tree, &user, name),
                Place::Named(name) => name.clone(),
            };
            (folder.as_str(), format!("{}/{name}", user.home))
        }
    };
    if tree.at(&at, libc::O_PATH | libc::O_DIRECTORY).is_err() {
        make_folders(&tree, &at, &user)?;
    }
    // By its descriptor: a link the distribution has on the way leads nowhere else.
    let target = tree.at(&at, libc::O_PATH | libc::O_DIRECTORY)?;
    let records = root.join(RECORDS).join(folder);
    // What was taken away with things still in it, which the kernel only moves aside.
    match std::fs::remove_dir_all(records.join("gone")) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
        _ => std::fs::create_dir_all(&records)?,
    }
    std::fs::set_permissions(&records, Permissions::from_mode(0o700))?;
    let options = format!(
        "uid={},gid={},fmode=0644,dmode=0755,records={}",
        user.uid,
        user.gid,
        records.display()
    );
    let flags = libc::MS_NOSUID | libc::MS_NODEV;
    mount_at(
        folder,
        Path::new(&path_of(&target)),
        "hosted",
        flags,
        &options,
    )
}

/// Makes the folders of `at` that are not there, as the user's.
fn make_folders(tree: &Root, at: &str, user: &user::User) -> io::Result<()> {
    let mut done = String::new();
    for name in at.split('/').filter(|name| !name.is_empty()) {
        let parent = tree.at(
            if done.is_empty() { "/" } else { &done },
            libc::O_PATH | libc::O_DIRECTORY,
        )?;
        let made = format!("{}/{name}", path_of(&parent));
        done = format!("{done}/{name}");
        match std::fs::create_dir(&made) {
            Ok(()) => chown(&made, Some(user.uid), Some(user.gid))?,
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error),
        }
    }
    Ok(())
}

fn mount_at(
    source: &str,
    target: &Path,
    kind: &str,
    flags: libc::c_ulong,
    options: &str,
) -> io::Result<()> {
    let source = CString::new(source)?;
    let target = CString::new(target.as_os_str().as_bytes())?;
    let kind = CString::new(kind)?;
    let options = CString::new(options)?;
    // SAFETY: every pointer is a NUL-terminated string that outlives the call.
    let done = unsafe {
        libc::mount(
            source.as_ptr(),
            target.as_ptr(),
            kind.as_ptr(),
            flags,
            options.as_ptr().cast(),
        )
    };
    if done == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn x_fr21_a_folder_is_made_where_the_host_folder_goes() {
        let folder = std::env::temp_dir().join(format!("dsl-shares-{}", std::process::id()));
        std::fs::create_dir_all(folder.join("home/ana")).unwrap();
        let tree = Root::open(&folder).unwrap();
        // SAFETY: these cannot fail.
        let (uid, gid) = unsafe { (libc::getuid(), libc::getgid()) };
        let ana = user::User {
            name: "ana".into(),
            uid,
            gid,
            home: "/home/ana".into(),
        };
        make_folders(&tree, "/home/ana/work/내 폴더", &ana).unwrap();
        assert!(folder.join("home/ana/work/내 폴더").is_dir());
        std::fs::remove_dir_all(folder).unwrap();
    }
}
