//! The service in the guest that tells the host of its windows (`guest/windows`), as the settings of the system have it. It
//! starts the agent beside it in each session that somebody logs on to, so nothing says that one is to begin.

use crate::settings::{Settings, BYTES, EXPANDING_TEXT, TEXTS};

const SERVICE: &str = "dswservice";
/// The files of the two below the folder of the system.
pub const PATH: &str = r"System32\dswservice.exe";
pub const AGENT_PATH: &str = r"System32\dswagent.exe";
/// The text service that the service tells Windows of, for apps of this kind of processor and for those of 32 bits.
pub const TEXT_PATH: &str = r"System32\dswtext.dll";
pub const TEXT_32_PATH: &str = r"SysWOW64\dswtext.dll";
/// What the service of a guest that is looked into starts once.
pub const PROBE_PATH: &str = r"System32\dswprobe.exe";

/// Where the settings of the programs say what begins for whoever logs on.
const LOGS_ON: &str = r"Microsoft\Windows NT\CurrentVersion\Winlogon";

/// Has nothing of Windows' own desktop begin for whoever logs on: the host's desktop has the windows, and is where programs
/// are opened. The setting is Windows' own, for a computer with another one. What begins instead is the agent's program,
/// which does nothing there but stay: Windows takes the end of it for a desktop that is gone.
pub fn add_to_programs(all: &mut Settings) {
    all.key(LOGS_ON).text("Shell", "dswagent.exe shell");
}

/// Says where the text service is that Windows knows by this name: for apps of 32 bits at another place of the settings,
/// which has a name of its own for them.
pub fn add_text(all: &mut Settings, for_32: bool) {
    const SERVICE: &str = "{3D7C4A0E-51B6-4C1F-8F5A-92E0C6D1B7F3}";
    let (below, path) = match for_32 {
        true => (r"Classes\WOW6432Node\CLSID", TEXT_32_PATH),
        false => (r"Classes\CLSID", TEXT_PATH),
    };
    all.key(&format!(r"{below}\{SERVICE}")).text("", "DSW");
    let file = all.key(&format!(r"{below}\{SERVICE}\InprocServer32"));
    let path = crate::settings::wide(&format!(r"%SystemRoot%\{path}"));
    file.set("", EXPANDING_TEXT, path);
    file.text("ThreadingModel", "Apartment");
}

/// What it may do beside what everybody may: ask for the rights of whoever is logged on, start a program with them,
/// and end the system.
/// It has no other right of the system's.
const RIGHTS: [&str; 5] = [
    "SeTcbPrivilege",
    "SeAssignPrimaryTokenPrivilege",
    "SeIncreaseQuotaPrivilege",
    "SeChangeNotifyPrivilege",
    "SeShutdownPrivilege",
];

/// Adds the service to the settings of a system, below the set of them at `set`.
pub fn add_to_system(all: &mut Settings, set: &str) {
    let service = all.key(&format!(r"{set}\Services\{SERVICE}"));
    let path = format!(r"%SystemRoot%\{PATH}");
    service.set("ImagePath", EXPANDING_TEXT, crate::settings::wide(&path));
    service.text("DisplayName", "App windows of DSW");
    service.text("Description", "Tells the computer that runs this system of the windows of its apps, so that it can show each as one of its own.");
    service.text("ObjectName", "LocalSystem");
    // A program of its own, which begins with the system. The system starts without it as well.
    for (name, number) in [("Type", 0x10), ("Start", 2), ("ErrorControl", 1)] {
        service.number(name, number);
    }
    let rights = RIGHTS.iter().flat_map(|one| one.encode_utf16().chain([0]));
    let rights = rights.chain([0]).flat_map(u16::to_le_bytes).collect();
    service.set("RequiredPrivileges", TEXTS, rights);
    // When it ends without a word it is started again at once, twice a day at the most: the time after which that is
    // forgotten in seconds, no text and no command, how many times are listed and where, and each with what is done (1
    // starts it) and after how long.
    let falls = [86_400, 0, 0, 3, 20, 1, 0, 1, 0, 0, 0u32];
    let falls = falls.into_iter().flat_map(u32::to_le_bytes).collect();
    service.set("FailureActions", BYTES, falls);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::disk::{for_a_start, OnDisk};
    use crate::hive::Hive;
    use crate::made;

    #[test]
    fn w_fr6_windows_finds_the_text_service_for_apps_of_both_kinds() {
        let own = OnDisk {
            has_text: true,
            has_text_32: true,
            ..OnDisk::default()
        };
        let file = crate::disk::programs_for_a_start(&made::system(), own).unwrap();
        crate::whole::check(&file).unwrap();
        let hive = Hive::read(&file).unwrap();
        for (below, folder) in [("", "System32"), (r"WOW6432Node\", "SysWOW64")] {
            let key = format!(
                r"Classes\{below}CLSID\{{3D7C4A0E-51B6-4C1F-8F5A-92E0C6D1B7F3}}\InprocServer32"
            );
            let key = hive.key(&key).unwrap();
            assert_eq!(key.text("ThreadingModel").as_deref(), Some("Apartment"));
            let at = format!(r"%SystemRoot%\{folder}\dswtext.dll");
            assert_eq!(key.text("").as_deref(), Some(&*at));
        }
        let file = crate::disk::programs_for_a_start(&made::system(), OnDisk::default()).unwrap();
        assert!(Hive::read(&file).unwrap().key(r"Classes\CLSID").is_none());
    }

    #[test]
    fn w_fr5_the_desktop_is_not_begun_where_the_service_shows_each_window() {
        let has = |has_service| {
            let own = OnDisk {
                has_service,
                ..OnDisk::default()
            };
            crate::disk::programs_for_a_start(&made::system(), own).unwrap()
        };
        let shell = |file: &[u8]| {
            let hive = Hive::read(file).unwrap();
            hive.key(LOGS_ON).and_then(|key| key.text("Shell"))
        };
        assert_eq!(shell(&has(true)).as_deref(), Some("dswagent.exe shell"));
        assert_eq!(shell(&has(false)), None);
    }

    #[test]
    fn w_fr5_the_service_begins_with_a_system_that_has_it_and_no_other_is_told_of_it() {
        let has = |has_service| {
            let own = OnDisk {
                has_service,
                ..OnDisk::default()
            };
            let file = for_a_start(&made::system(), own).unwrap();
            crate::whole::check(&file).unwrap();
            file
        };
        let service = format!(r"ControlSet001\Services\{SERVICE}");
        let with = has(true);
        let key = Hive::read(&with).unwrap().key(&service).unwrap();
        assert_eq!(key.number("Start"), Some(2));
        assert_eq!(key.number("Type"), Some(0x10));
        assert_eq!(key.text("ObjectName").as_deref(), Some("LocalSystem"));
        let values = key.values().unwrap();
        let falls = values.iter().find(|(name, ..)| name == "FailureActions");
        assert_eq!(falls.unwrap().2.len(), 44);
        // The account of the apps is made before the first start ends, and all of that has room in the one line.
        let line = |file: &[u8]| {
            let setup = Hive::read(file).unwrap().key("Setup").unwrap();
            setup.text("CmdLine").unwrap()
        };
        assert!(line(&with).ends_with("&&dswservice anew"));
        assert!(line(&with).contains("dswservice first)") && line(&with).len() < 260);
        let without = has(false);
        assert!(!line(&without).contains("dswservice"));
        assert!(Hive::read(&without).unwrap().key(&service).is_none());
    }
}
