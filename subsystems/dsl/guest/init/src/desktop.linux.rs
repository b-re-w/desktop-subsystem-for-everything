//! The layers of a desktop that has files of its own, and its place in the distribution that runs
//! ([`dsl_integration::desktop`]). Nothing of it runs by itself.
//!
//! Its tree is only read: what its users write goes to the distribution's folders, and what they install to the
//! distribution. The first layer is what DSL adds, before what was written in the desktop while it was a system of its
//! own, whose users are the distribution's now.

use std::fs;
use std::io;
use std::path::Path;
use std::process::{Command, Stdio};

use dsl_base_protocol::settings::JOINS;
use dsl_integration::desktop::{name_of, settings_profile, FROM_THE_SYSTEM, SHARED, SYSTEM};
use dsl_integration::desktop_here::{self, LOCAL_TIME, USERS};

use crate::distribution::{self, Distribution};
use crate::sys::{self, mount};
use crate::units::Addition;

/// The word with which this program is run once more to end what runs in a desktop.
pub const END: &str = "end-desktop";

/// Where a program's settings database is chosen.
const PROFILE: &str = "/etc/dconf/profile/user";

/// The distribution that `id` is a desktop of.
pub fn distribution_of(id: &str) -> &str {
    id.split_once(JOINS)
        .map_or(id, |(distribution, _)| distribution)
}

/// What DSL has in the tree before the desktop's own files. `own` reads one of those.
fn additions(name: &str, own: impl Fn(&str) -> Option<String>) -> Vec<Addition> {
    let link = |path: String, target: String| Addition::Link { path, target };
    let of_system = FROM_THE_SYSTEM.iter();
    let of_system =
        of_system.map(|file| link(format!("/etc/{file}"), format!("{SYSTEM}/etc/{file}")));
    let mut all: Vec<Addition> = of_system.collect();
    all.push(link("/etc/passwd".into(), USERS.into()));
    all.push(link("/etc/localtime".into(), LOCAL_TIME.into()));
    all.push(Addition::File {
        path: PROFILE.into(),
        bytes: settings_profile(&own(PROFILE).unwrap_or_default(), name).into_bytes(),
        mode: 0o644,
    });
    all
}

/// Puts the tree of the desktop `id`, whose disks are mounted, together and into the distribution whose first program
/// is `systemd`.
pub fn place(id: &str, systemd: libc::pid_t, sandbox: bool) -> io::Result<()> {
    let [root, added, user, system] = Distribution::layers(id);
    mount("tmpfs", &added, "tmpfs", libc::MS_NODEV, "mode=0755")?;
    let own = |path: &str| {
        let path = path.trim_start_matches('/');
        let layers = [&user, &system].into_iter();
        layers
            .map(|layer| layer.join(path))
            .find_map(|file| fs::read_to_string(file).ok())
    };
    let name = name_of(id);
    let mut all = crate::parts::for_programs(&user, &system, sandbox);
    all.extend(additions(name, own));
    distribution::add_all(&added, &system, &all)?;
    for folder in SHARED.iter().chain(&["/run"]) {
        // The folders it is in are made, and it with them.
        distribution::make_in(&added, &system, folder)?;
    }
    let layers = format!(
        "lowerdir={}:{}:{}",
        added.display(),
        user.display(),
        system.display()
    );
    mount("overlay", &root, "overlay", libc::MS_RDONLY, &layers)?;
    desktop_here::follow(&Distribution::root(distribution_of(id)))?;
    desktop_here::show(systemd, &root, name)
}

/// Begins to end all that runs in the desktop `id`, by a process of its own, as it may take a while.
pub fn begin_end(id: &str, systemd: libc::pid_t, force: bool) -> io::Result<libc::pid_t> {
    let child = Command::new(std::env::current_exe()?)
        .args([END, id, &systemd.to_string()])
        .args(force.then_some("force"))
        .stdin(Stdio::null())
        .spawn()?;
    Ok(child.id() as libc::pid_t)
}

/// The whole of that process.
pub fn end_main(id: &str) -> ! {
    let systemd = std::env::args().nth(3).and_then(|word| word.parse().ok());
    let force = std::env::args().nth(4).is_some();
    let done = systemd
        .ok_or_else(|| io::ErrorKind::InvalidInput.into())
        .and_then(|systemd| desktop_here::end(systemd, name_of(id), force));
    if let Err(why) = &done {
        eprintln!("dsl-init: {id} does not end: {why}");
    }
    std::process::exit(i32::from(done.is_err()));
}

/// Takes the desktop `id` out of the distribution whose first program is `systemd`, and lets go of its files. Nothing
/// runs in it.
pub fn take_away(id: &str, systemd: libc::pid_t) {
    if let Err(why) = desktop_here::take_away(systemd, name_of(id)) {
        eprintln!("dsl-init: {id} is still seen: {why}");
    }
    Distribution::clear(id);
}

/// Makes the tree of the desktop `name` this process's `/`, in the distribution that it is a process of. The
/// distribution's other processes keep theirs.
pub fn enter(name: &str) -> io::Result<()> {
    // SAFETY: changes this process's own namespace.
    if unsafe { libc::unshare(libc::CLONE_NEWNS) } != 0 {
        return Err(sys::fail("a namespace of mounts"));
    }
    let flags = libc::MS_REC | libc::MS_SLAVE;
    mount("none", Path::new("/"), "", flags, "")?;
    sys::enter(Path::new(&dsl_integration::desktop::tree(name)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn x_fr39_the_users_and_the_settings_of_a_desktop_are_placed_before_its_own() {
        let own = |path: &str| (path == PROFILE).then(|| "user-db:user\nsystem-db:x\n".to_owned());
        let all = additions("zorin", own);
        let leads = |wanted: &str| {
            all.iter().find_map(|one| match one {
                Addition::Link { path, target } if path == wanted => Some(target.as_str()),
                _ => None,
            })
        };
        assert_eq!(leads("/etc/group"), Some("/run/dsl/system/etc/group"));
        assert_eq!(leads("/etc/passwd"), Some(USERS));
        assert!(all.iter().any(|one| matches!(
            one,
            Addition::File { path, bytes, .. }
                if path == PROFILE && bytes == b"user-db:zorin\nsystem-db:x\n"
        )));
        assert_eq!(distribution_of("ubuntu-26.04+zorin"), "ubuntu-26.04");
    }
}
