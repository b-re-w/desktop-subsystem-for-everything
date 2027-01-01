//! What is asked of the host's user when a program of a distribution wants root's rights, and what has the
//! distribution's `sudo` ask it.
//!
//! The distribution decides itself who may have them, with the password of its user. The host's user can choose
//! Windows Hello or an administrator's consent in its place, for their own user of the distribution alone. What
//! is shown of a request is what the kernel and polkit say of the program, and no words of its own.

use crate::units::PROGRAM;

/// Where the program listens that asks for polkit ([`crate::agent`]), in every distribution.
pub const SOCKET: &str = "/run/dsl/approval";

/// The units that start it once it is asked for.
pub fn units() -> [(&'static str, String, bool); 2] {
    [
        (
            "dsl-approval.socket",
            format!(
                "\
[Unit]
Description=Programs that ask for root's rights
[Socket]
ListenStream={SOCKET}
SocketMode=0600
"
            ),
            true,
        ),
        (
            "dsl-approval.service",
            format!(
                "\
[Unit]
Description=Asks the user when a program wants root's rights
StartLimitIntervalSec=0
# A program of an early unit may wait for it.
DefaultDependencies=no
Conflicts=shutdown.target
Before=shutdown.target
[Service]
ExecStart={PROGRAM} agent
"
            ),
            false,
        ),
    ]
}

pub use dsl_integration_protocol::root::{Answer, By, Request};

/// Debian's own way to add to what all of its programs ask at a login.
pub const PROFILE: &str = "/usr/share/pam-configs/dsl-approval";
/// The file it makes, by which it is seen whether that is in there.
pub const LOGINS: &str = "etc/pam.d/common-auth";
/// Elsewhere `sudo` is told of a list of its own, which begins with this and goes on with the distribution's.
pub const SUDOERS: &str = "/etc/sudoers.d/60-dsl-approval";
pub const SUDO_LIST: &str = "/etc/pam.d/dsl-sudo";

pub fn profile() -> String {
    let lines = format!(
        "\t[success=ignore default=1]\tpam_succeed_if.so quiet service in sudo:sudo-i\n\
         \t[success=end default=ignore]\tpam_exec.so quiet seteuid {PROGRAM} approve\n"
    );
    format!(
        "Name: Consent of the host's user for sudo\n\
         Default: yes\n\
         Priority: 1024\n\
         Auth-Type: Primary\n\
         Auth:\n{lines}\
         Auth-Initial:\n{lines}"
    )
}

pub fn sudoers() -> String {
    "Defaults pam_service=dsl-sudo\nDefaults pam_login_service=dsl-sudo\n".to_owned()
}

pub fn sudo_list() -> String {
    let others: String = ["auth", "account", "password", "session"]
        .map(|kind| format!("{kind}\tinclude\tsudo\n"))
        .concat();
    format!(
        "#%PAM-1.0\nauth\t[success=done default=ignore]\tpam_exec.so quiet seteuid {PROGRAM} \
         approve\n{others}"
    )
}

/// Whether `sudo`, started with `words`, may not ask anybody.
pub fn asks_nobody<'a>(words: impl Iterator<Item = &'a str>) -> bool {
    // Options whose value is a word of its own, which is no option.
    const WITH_VALUE: &str = "CDghpRrTtUu";
    let mut words = words.skip(1);
    while let Some(word) = words.next() {
        let Some(short) = word.strip_prefix('-') else {
            return false;
        };
        if let Some(long) = short.strip_prefix('-') {
            match long {
                "" => return false,
                "non-interactive" => return true,
                _ => continue,
            }
        }
        for (at, letter) in short.char_indices() {
            if letter == 'n' {
                return true;
            }
            if WITH_VALUE.contains(letter) {
                if at + 1 == short.len() {
                    words.next();
                }
                break;
            }
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn l_fr29_sudo_without_a_question_asks_nobody() {
        let asks_nobody = |line: &str| super::asks_nobody(line.split(' '));
        for line in [
            "sudo -n true",
            "sudo -u ana -n true",
            "sudo -kn",
            "sudo --non-interactive a",
        ] {
            assert!(asks_nobody(line), "{line}");
        }
        for line in [
            "sudo apt -n",
            "sudo -u n true",
            "sudo -un true",
            "sudo -- -n",
            "sudo",
        ] {
            assert!(!asks_nobody(line), "{line}");
        }
    }

    #[test]
    fn l_fr29_only_sudo_asks_for_consent_and_the_password_follows() {
        let profile = profile();
        let lines: Vec<&str> = profile
            .lines()
            .filter(|line| line.starts_with('\t'))
            .collect();
        assert!(lines[0].contains("default=1") && lines[0].ends_with("sudo:sudo-i"));
        assert!(lines[1].contains("default=ignore") && lines[1].ends_with(" approve"));
        assert!(sudo_list().contains("auth\tinclude\tsudo\n"));
    }
}
