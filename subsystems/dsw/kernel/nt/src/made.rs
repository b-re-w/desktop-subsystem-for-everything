//! Settings of our own (hives of the registry), for a guest that is started from files without any.
//!
//! They have what the kernel's start asks for and nothing else: which set of settings holds, the tables of
//! letters, and the lists of drivers, which are empty. They say nothing of any computer or user.

use crate::release::Release;
use crate::settings::{wide, Settings, TEXTS};

/// The hive `SYSTEM`.
pub fn system() -> Vec<u8> {
    let mut all = Settings::default();
    for empty in [
        "Enum",
        "Services",
        r"Control\Session Manager\Memory Management",
    ] {
        all.key(&format!(r"ControlSet001\{empty}"));
    }
    add_to_system(&mut all);
    all.file("SYSTEM")
}

/// Adds what a new system has from whoever installs it, and not from its parts. The letters are those of a
/// system in English until the guest has its user's.
pub fn add_to_system(all: &mut Settings) {
    let pages = all.key(r"ControlSet001\Control\Nls\CodePage");
    for (name, text) in [
        ("1252", "c_1252.nls"),
        ("437", "c_437.nls"),
        ("ACP", "1252"),
        ("OEMCP", "437"),
        ("MACCP", "10000"),
    ] {
        pages.text(name, text);
    }
    let language = all.key(r"ControlSet001\Control\Nls\Language");
    language.text("Default", "0409");
    language.text("InstallLanguage", "0409");
    let kind = all.key(r"ControlSet001\Control\ProductOptions");
    kind.text("ProductType", "WinNT");
    // It has sessions, as every system since has.
    kind.set(
        "ProductSuite",
        TEXTS,
        [wide("Terminal Server"), vec![0; 2]].concat(),
    );
    let locale = all.key(r"ControlSet001\Control\Nls\Locale");
    for name in ["", "(Default)"] {
        locale.text(name, "00000409");
    }
    // The firmware's clock has the time of Greenwich.
    let clock = all.key(r"ControlSet001\Control\TimeZoneInformation");
    clock.number("RealTimeIsUniversal", 1);
    let select = all.key("Select");
    for (name, number) in [
        ("Current", 1),
        ("Default", 1),
        ("Failed", 0),
        ("LastKnownGood", 1),
    ] {
        select.number(name, number);
    }
}

/// The hive `SOFTWARE` of a system that is `release`.
pub fn software(release: &Release) -> Vec<u8> {
    let mut all = Settings::default();
    add_to_software(&mut all, release);
    all.file("SOFTWARE")
}

/// Adds which release the system says it is.
pub fn add_to_software(all: &mut Settings, release: &Release) {
    let about = all.key(r"Microsoft\Windows NT\CurrentVersion");
    about.text("CurrentBuildNumber", &release.build.to_string());
    about.text("DisplayVersion", release.name);
    // The first program looks here for where it is.
    about.text("SystemRoot", r"C:\Windows");
    about.text("PathName", r"C:\Windows");
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hive::Hive;
    use crate::release;

    #[test]
    fn w_fr4_the_settings_of_our_own_say_what_the_start_asks_for() {
        let system = system();
        let hive = Hive::read(&system).unwrap();
        let select = hive.key("Select").unwrap();
        assert_eq!(select.number("Current"), Some(1));
        let pages = hive.key(r"ControlSet001\Control\Nls\CodePage").unwrap();
        let number = pages.text("ACP").unwrap();
        assert_eq!(pages.text(&number).as_deref(), Some("c_1252.nls"));
        assert!(hive
            .key(r"ControlSet001\Services")
            .unwrap()
            .keys()
            .unwrap()
            .is_empty());
        for one in release::SUPPORTED {
            let software = software(one);
            assert_eq!(release::of(&Hive::read(&software).unwrap()), Ok(*one));
        }
    }
}
