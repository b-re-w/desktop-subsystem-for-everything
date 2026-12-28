//! What a guest writes down of itself from its start on, for whoever looks for why something in it does not work. Windows
//! has parts that tell of what they do, each by a public name, and a list of who is to be heard from the start on.

use crate::settings::Settings;

/// Something that is looked into: the file that it is written into is `System32\LogFiles\WMI\<name>.etl`.
pub struct Trace {
    name: &'static str,
    /// What tells it from every other one.
    id: &'static str,
    /// Which parts of Windows are heard, with the kinds of their events. 0 is all of them.
    parts: &'static [(&'static str, u64)],
}

/// What Windows does with its displays: what is asked of a driver, what changed with a monitor, and what a driver did
/// wrong.
pub const DISPLAYS: Trace = Trace {
    name: "DswScreen",
    id: "{2F6C1B0E-7A35-4D19-B8E2-50D4C3917AF6}",
    parts: &[(
        "{802ec45a-1e99-4b83-9920-87c98277ba9d}",
        0x1 | 0x100 | 0x400 | 0x1_0000 | 0x40_0000,
    )],
};

/// What Windows does when an app of a package is opened: the shell, what runs apps, what may run by the rules of whoever
/// manages the computer, and what is installed.
pub const APPS: Trace = Trace {
    name: "DswApps",
    id: "{71B0A8D4-3C52-4E6F-9A17-C4E8D20B5F93}",
    parts: &[
        ("{315a8872-923e-4ea2-9889-33cd4754bf64}", 0),
        ("{f1ef270a-0d32-4352-ba52-dbab41e1d859}", 0),
        ("{bff15e13-81bf-45ee-8b16-7cfead00da86}", 0),
        ("{3cb2a168-fe19-4a4e-bdad-dcf422f13473}", 0),
        ("{cbda4dbf-8d5d-4f69-9578-be14aa540d22}", 0),
        ("{8127f6d4-59f9-4abf-8952-3e3a02073d5f}", 0),
        ("{d49918cf-9489-4bf1-9d7b-014d864cf71f}", 0),
        ("{89592015-d996-4636-8f61-066b5d4dd739}", 0),
        // Those that tell why, each by the name that Windows' maker lists it under in a profile for such recordings:
        // ActivationManager, AppLifeCycle, ProcessLifetimeManager, HostActivityManager, Application.Service,
        // BrokerInfrastructure, AppXDeploymentServer, TwinAPI and the library of COM.
        ("{cf7f94b3-08dc-5257-422f-497d7dc86ab3}", 0),
        ("{ef00584a-2655-462c-bc24-e7de630e7fbf}", 0),
        ("{072665fb-8953-5a85-931d-d06aeab3d109}", 0),
        ("{f6a774e5-2fc7-5151-6220-e514f1f387b6}", 0),
        ("{ac01ece8-0b79-5cdb-9615-1b6a4c5fc871}", 0),
        ("{63b6c2d2-0440-44de-a674-aa51a251b123}", 0),
        ("{fe762fb1-341a-4dd4-b399-be1868b3d918}", 0),
        ("{5f0e257f-c224-43e5-9555-2adcb8540a58}", 0),
        ("{1aff6089-e863-4d36-bdfd-3581f07440be}", 0),
        // Who looks at the licence of an app before it is opened, and says why one has none: Microsoft-Windows-Store,
        // Microsoft.Windows.LicenseManager.Telemetry and Microsoft-Client-Licensing-Platform.
        ("{9c2a37f3-e5fd-5cae-bcd1-43dafeee1ff0}", 0),
        ("{8fb3af3a-a324-5082-f052-1c0f840e7374}", 0),
        ("{b6cc0d55-9ecc-49a8-b929-2b9022426f2a}", 0),
    ],
};

/// The settings `file` of a system that writes down what `trace` is of.
pub fn traced(file: &[u8], trace: &Trace) -> Result<Vec<u8>, String> {
    const LONG_NUMBER: u32 = 11;
    let set = crate::disk::current(&crate::hive::Hive::read(file)?)?;
    let mut more = Settings::default();
    let session = more.key(&format!(r"{set}\Control\WMI\Autologger\{}", trace.name));
    session.text("Guid", trace.id);
    // In MiB. What was seen until then is what counts, and a guest that is ended keeps what was written each second.
    for (name, number) in [("Start", 1), ("MaxFileSize", 64), ("FlushTimer", 1)] {
        session.number(name, number);
    }
    for (part, kinds) in trace.parts {
        let part = session.key(part);
        part.number("Enabled", 1);
        part.number("EnableLevel", 5);
        part.set("MatchAnyKeyword", LONG_NUMBER, kinds.to_le_bytes().to_vec());
    }
    crate::settings::with(file, &more)
}

/// The settings `file` of the programs with the policy "Admin Approval Mode for the Built-in Administrator account" on:
/// what that account opens runs without its rights then, until the user says otherwise, as with every other account. It
/// is for finding out whether something fails only for a program with all rights.
pub fn with_split_administrator(file: &[u8]) -> Result<Vec<u8>, String> {
    let mut more = Settings::default();
    let policies = more.key(r"Microsoft\Windows\CurrentVersion\Policies\System");
    policies.number("FilterAdministratorToken", 1);
    crate::settings::with(file, &more)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hive::Hive;

    #[test]
    fn w_fr4_the_administrator_is_as_others_are_when_asked_for() {
        let file = with_split_administrator(&Settings::default().file("SOFTWARE")).unwrap();
        crate::whole::check(&file).unwrap();
        let hive = Hive::read(&file).unwrap();
        let policies = hive.key(r"Microsoft\Windows\CurrentVersion\Policies\System");
        let is_split = policies.unwrap().number("FilterAdministratorToken");
        assert_eq!(is_split, Some(1));
    }

    #[test]
    fn w_fr5_what_windows_does_is_written_down_when_asked_for() {
        let mut file = crate::made::system();
        for (trace, parts) in [(DISPLAYS, 1), (APPS, 20)] {
            file = traced(&file, &trace).unwrap();
            crate::whole::check(&file).unwrap();
            let hive = Hive::read(&file).unwrap();
            let session = format!(r"ControlSet001\Control\WMI\Autologger\{}", trace.name);
            let session = hive.key(&session).unwrap();
            assert_eq!(session.number("Start"), Some(1));
            assert!(session.text("Guid").is_some());
            let heard = session.keys().unwrap();
            assert_eq!(heard.len(), parts);
            assert!(heard.iter().all(|one| one.number("Enabled") == Some(1)));
        }
    }
}
