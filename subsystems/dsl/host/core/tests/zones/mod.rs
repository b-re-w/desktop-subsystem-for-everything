//! A distribution in the time zone of its host.

use super::*;

/// Runs a program of the host's, and gives what it says, or why it failed.
fn host(command: &str, words: &[&str]) -> Result<String, String> {
    let done = Command::new(command).args(words).output();
    let done = done.map_err(|why| format!("{command}: {why}"))?;
    match done.status.success() {
        true => Ok(String::from_utf8_lossy(&done.stdout).trim().to_owned()),
        false => Err(format!(
            "{command} {words:?}: {}",
            String::from_utf8_lossy(&done.stderr)
        )),
    }
}

/// Sets the host's time zone, by the name that Windows has it by or by the one of all others.
fn set(windows: &str, other: &str) -> Result<String, String> {
    match cfg!(windows) {
        true => host("tzutil", &["/s", windows]),
        false => host("sudo", &["timedatectl", "set-timezone", other]),
    }
}

/// The host's time zone, which is the one from before again once this is dropped.
struct HostZone(String);

impl HostZone {
    fn now() -> HostZone {
        let name = match cfg!(windows) {
            true => host("tzutil", &["/g"]),
            false => host("timedatectl", &["show", "--property=Timezone", "--value"]),
        };
        HostZone(name.unwrap())
    }
}

impl Drop for HostZone {
    fn drop(&mut self) {
        if let Err(why) = set(&self.0, &self.0) {
            eprintln!("the computer's time zone is not {} again: {why}", self.0);
        }
    }
}

/// How far the distribution's clock is from Greenwich's in January, whatever the day is.
fn offset(shell: &Shell) -> String {
    shell
        .must(&["date", "-d", "2026-01-15", "+%z"])
        .trim()
        .to_owned()
}

/// Sleeps until the distribution is in another time zone than before. The guest hears of it by itself, a moment after
/// the host has it.
fn becomes(shell: &Shell, wanted: &str) {
    let script = format!(
        "i=0; until [ \"$(date -d 2026-01-15 +%z)\" = {wanted} ]; do \
         i=$((i + 1)); [ $i -lt 300 ] || exit 1; sleep 0.1; done"
    );
    let done = shell.feed(&["sh"], &script);
    assert!(
        done.status.success(),
        "it stays at {} and not at {wanted}",
        offset(shell)
    );
}

/// No start of it may say this, whatever its clock is.
fn no_complaint(shell: &Shell) {
    let log = shell.log();
    let said = log
        .lines()
        .find(|line| line.contains("is not in the host's time zone"));
    assert_eq!(said, None);
}

#[test]
#[ignore = "needs DSL's kernel and a distribution's image, and sets the computer's time zone"]
fn l_fr1_a_distribution_is_in_the_hosts_time_zone_and_follows_it() {
    let _before = HostZone::now();
    set("Korea Standard Time", "Asia/Seoul").unwrap();
    let shell = shell("zones");
    assert_eq!(offset(&shell), "+0900");
    let link = shell.must(&["readlink", "-f", "/etc/localtime"]);
    assert!(link.trim().ends_with("/Asia/Seoul"), "{link}");

    // While it runs. India's has another name in Windows' library than in the distribution.
    set("India Standard Time", "Asia/Kolkata").unwrap();
    becomes(&shell, "+0530");
    no_complaint(&shell);

    // Its user has it stay where it is.
    let own = "printf '[time]\\nuseWindowsTimezone=false\\n' > /etc/wsl.conf";
    shell.script(own);
    shell.power_off();
    set("Korea Standard Time", "Asia/Seoul").unwrap();
    assert_eq!(offset(&shell), "+0530");
    // Nothing comes of a change either: the next one that counts would be seen after it.
    set("Tokyo Standard Time", "Asia/Tokyo").unwrap();
    shell.must(&["sleep", "2"]);
    assert_eq!(offset(&shell), "+0530");
    no_complaint(&shell);

    // What is chosen on the host comes before that file.
    shell.power_off();
    let chosen = program(&shell.programs, "dsl")
        .arg("--state")
        .arg(&shell.state)
        .args(["option", &shell.id, "time-zone", "on"])
        .status()
        .unwrap();
    assert!(chosen.success());
    assert_eq!(offset(&shell), "+0900");
    no_complaint(&shell);
}
