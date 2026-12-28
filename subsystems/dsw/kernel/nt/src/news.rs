//! The service in the guest that tells the host of its windows (`guest/windows`), as the settings of the system have it. It
//! starts the agent beside it in each session that somebody logs on to, so nothing says that one is to begin.

use crate::settings::{Settings, BYTES, EXPANDING_TEXT, TEXTS};

const SERVICE: &str = "dswservice";
/// The files of the two below the folder of the system.
pub const PATH: &str = r"System32\dswservice.exe";
pub const AGENT_PATH: &str = r"System32\dswagent.exe";
/// What the service of a guest that is looked into starts once.
pub const PROBE_PATH: &str = r"System32\dswprobe.exe";

/// What it may do beside what everybody may: ask for the rights of whoever is logged on, and start a program with them.
/// It has no other right of the system's.
const RIGHTS: [&str; 4] = [
    "SeTcbPrivilege",
    "SeAssignPrimaryTokenPrivilege",
    "SeIncreaseQuotaPrivilege",
    "SeChangeNotifyPrivilege",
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
        let without = has(false);
        assert!(Hive::read(&without).unwrap().key(&service).is_none());
    }
}
