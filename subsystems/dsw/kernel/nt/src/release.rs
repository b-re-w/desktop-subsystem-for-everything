//! Which release of the guest's system may be started. DSW chooses it, and starts no other: what differs
//! between two builds is found out before a user meets it.

use crate::hive::Hive;
use crate::Result;

/// A release, as the system says it of itself in its settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Release {
    /// What its maker calls it.
    pub name: &'static str,
    /// The number of its build. The kernel's own file may say an older one: a release can turn on what
    /// the one before brought already.
    pub build: u32,
}

/// The releases DSW starts.
pub const SUPPORTED: &[Release] = &[Release {
    name: "26H2",
    build: 26300,
}];

const ABOUT: &str = r"Microsoft\Windows NT\CurrentVersion";

/// The release that the settings of an installed system's programs (its hive `SOFTWARE`) name, or why it
/// is not started.
pub fn of(settings: &Hive<'_>) -> Result<Release> {
    let about = settings.key(ABOUT);
    let read = |name: &str| about.and_then(|about| about.text(name));
    let build = read("CurrentBuildNumber").ok_or("the installed system does not say its build")?;
    let name = read("DisplayVersion").unwrap_or_else(|| "a release without a name".to_owned());
    allowed(&build, &name)
}

/// The release that says `build` and `name` of itself, or why it is not started.
pub fn allowed(build: &str, name: &str) -> Result<Release> {
    let number: Option<u32> = build.parse().ok();
    let found = SUPPORTED.iter().find(|one| Some(one.build) == number);
    found.copied().ok_or_else(|| {
        let names: Vec<String> = (SUPPORTED.iter())
            .map(|one| format!("{} (build {})", one.name, one.build))
            .collect();
        format!(
            "the installed system is {name} (build {build}), and this version of DSW starts {}",
            names.join(", ")
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn w_fr3_a_release_that_is_not_supported_is_not_started_and_the_reason_is_said() {
        assert_eq!(allowed("26300", "26H2").unwrap().name, "26H2");
        for (build, name) in [("26200", "25H2"), ("26301", "x"), ("", "26H2")] {
            let why = allowed(build, name).unwrap_err();
            assert!(why.contains(name) && why.contains("26H2"), "{why}");
        }
    }
}
