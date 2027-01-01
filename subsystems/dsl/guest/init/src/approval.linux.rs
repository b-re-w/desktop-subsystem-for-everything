//! What a distribution gets so that `sudo` asks the host's user for their consent, where that was chosen
//! ([`dsl_integration::approval`]).

use std::path::Path;

use dsl_integration::approval::{profile, sudo_list, sudoers, LOGINS, PROFILE, SUDOERS, SUDO_LIST};
use dsl_integration::units::PROGRAM;

use crate::units::{Addition, Scope};

const UNIT: &str = "dsl-approval-logins.service";

/// What a distribution that starts gets. `layers` are what the user changed in it and the publisher's files, and
/// `is_on` says that a consent may count.
///
/// Debian's and Ubuntu's own program writes what all programs ask at a login, from a file of each that has
/// something to add, and keeps a list that the user wrote by hand. So it runs once as this is turned on, and once
/// after it is turned off. Elsewhere `sudo` is told of another list.
pub fn additions(is_on: bool, layers: [&Path; 2]) -> Vec<Addition> {
    let there = |path: &str| layers.iter().any(|layer| layer.join(path).exists());
    let file = |path: &str, text: String, mode| Addition::File {
        path: path.to_owned(),
        bytes: text.into_bytes(),
        mode,
    };
    if !there("usr/sbin/pam-auth-update") {
        if !is_on || !there("etc/sudoers.d") {
            return Vec::new();
        }
        return vec![
            file(SUDOERS, sudoers(), 0o440),
            file(SUDO_LIST, sudo_list(), 0o644),
        ];
    }
    let logins = layers.iter().find_map(|layer| std::fs::read_to_string(layer.join(LOGINS)).ok());
    let has = logins.is_some_and(|logins| logins.contains(&format!("{PROGRAM} approve")));
    let mut all = Vec::new();
    if is_on {
        all.push(file(PROFILE, profile(), 0o644));
    }
    if has != is_on {
        all.push(Addition::Unit {
            scope: Scope::System,
            name: UNIT.to_owned(),
            // One of them writes at a time.
            text: format!(
                "[Unit]\n\
                 Description=Has sudo ask as the settings of DSL say\n\
                 DefaultDependencies=no\n\
                 After={} dsl-cuda-sessions.service\n\
                 [Service]\n\
                 Type=oneshot\n\
                 Environment=DEBIAN_FRONTEND=noninteractive\n\
                 ExecStart=-/usr/sbin/pam-auth-update --package\n",
                crate::units::TARGET
            ),
            started: true,
        });
    }
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn l_fr29_sudo_asks_for_consent_once_that_is_chosen_and_no_more_after() {
        let root = std::env::temp_dir().join(format!("dsl-approval-{}", std::process::id()));
        let (user, image) = (root.join("user"), root.join("image"));
        let write = |path: &Path, text: &str| {
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        };
        let names = |is_on| -> Vec<String> {
            let all = additions(is_on, [&user, &image]).into_iter();
            all.map(|one| match one {
                Addition::File { path, .. } => path,
                Addition::Unit { name, .. } => name,
                _ => unreachable!(),
            })
            .collect()
        };
        // A distribution without sudo, and one that reads a list for each program.
        assert!(names(true).is_empty());
        std::fs::create_dir_all(image.join("etc/sudoers.d")).unwrap();
        assert_eq!(names(true), [SUDOERS, SUDO_LIST]);
        assert!(names(false).is_empty());
        // Debian's.
        write(&image.join("usr/sbin/pam-auth-update"), "");
        write(&image.join(LOGINS), "auth required pam_unix.so\n");
        assert!(names(false).is_empty());
        assert_eq!(names(true), [PROFILE, UNIT]);
        // It ran: the list is the user's own now.
        write(&user.join(LOGINS), &format!("auth x pam_exec.so quiet seteuid {PROGRAM} approve\n"));
        assert_eq!(names(true), [PROFILE]);
        assert_eq!(names(false), [UNIT]);
        std::fs::remove_dir_all(root).unwrap();
    }
}
