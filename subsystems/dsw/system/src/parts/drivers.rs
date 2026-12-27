//! Which drivers a system has for which devices. The parts say all of it among the system's settings, and a new system has
//! it in two files: what a start needs before there is a disk is in the one that a loader reads, and the rest in one of
//! its own (`DRIVERS`), which is opened when a device comes that nothing in the first is for.

use std::collections::HashSet;

use dsw_nt::settings::Settings;

const ALL: &str = "DriverDatabase";
const PACKAGES: &str = "DriverPackages";
const FILES: &str = "DriverInfFiles";
const DEVICES: &str = "DeviceIds";

/// The classes of devices whose drivers are in the first file, as the maker's image has them: buses, disks and what is
/// between them, processors, keyboards and mice, and what they are updated by. A class is in one of the two as a whole.
const FIRST: [&str; 36] = [
    "13cfe1b1-6b17-424c-ac3f-16ace8733898",
    "36fc9e60-c465-11cf-8056-444553540000",
    "4d36e965-e325-11ce-bfc1-08002be10318",
    "4d36e966-e325-11ce-bfc1-08002be10318",
    "4d36e967-e325-11ce-bfc1-08002be10318",
    "4d36e969-e325-11ce-bfc1-08002be10318",
    "4d36e96a-e325-11ce-bfc1-08002be10318",
    "4d36e96b-e325-11ce-bfc1-08002be10318",
    "4d36e96f-e325-11ce-bfc1-08002be10318",
    "4d36e977-e325-11ce-bfc1-08002be10318",
    "4d36e978-e325-11ce-bfc1-08002be10318",
    "4d36e97b-e325-11ce-bfc1-08002be10318",
    "4d36e97d-e325-11ce-bfc1-08002be10318",
    "4d36e980-e325-11ce-bfc1-08002be10318",
    "50127dc3-0f36-415e-a6cc-4cb3be910b65",
    "5099944a-f6b9-4057-a056-8c550228544c",
    "533c5b84-ec70-11d2-9505-00c04f79deaf",
    "53487c23-680f-4585-acc3-1f10d6777e82",
    "53966cb1-4d46-4166-bf23-c522403cd495",
    "53b3cf03-8f5a-4788-91b6-d19ed9fcccbf",
    "53ccb149-e543-4c84-b6e0-bce4f6b7e806",
    "6bdd1fc1-810f-11d0-bec7-08002be2092f",
    "71a27cdd-812a-11d0-bec7-08002be2092f",
    "72631e54-78a4-11d0-bcf7-00aa00b7b32a",
    "745a17a0-74d3-11d0-b6fe-00a0c90f57da",
    "75416e63-5912-4dfa-ae8f-3efaccaffb14",
    "88bae032-5a81-49f0-bc3d-a4ff138216d6",
    "9d6d66a6-0b0c-4563-9077-a0e9a7955ae4",
    "9da2b80f-f89f-4a49-a5c2-511b085b9e8a",
    "a0a588a4-c46f-4b37-b7ea-c82fe89870c6",
    "bbbe8734-08fa-4966-b6a6-4e5ad010cdd7",
    "d48179be-ec20-11d1-b6b8-00c04fa372a7",
    "d94ee5d8-d189-4994-83d2-f68d7d41b0e6",
    "e2f84ce7-8efa-411c-aa69-97454ca4cb57",
    "e6f1aa1c-7f3b-4473-b2e8-c97d8ac71d53",
    "f2e7dd72-6468-4e36-b6f1-6488f42c1b52",
];

/// The class that a package is of, as it is written in the names of keys. It is behind the first eight bytes of its
/// version.
fn class(version: &[u8]) -> Option<String> {
    let class: [u8; 16] = version.get(8..24)?.try_into().ok()?;
    let [a, b, c, d, e, f, g, h, rest @ ..] = class;
    let first = u32::from_le_bytes([a, b, c, d]);
    let [second, third] = [[e, f], [g, h]].map(u16::from_le_bytes);
    let rest: String = rest.iter().map(|byte| format!("{byte:02x}")).collect();
    let (fourth, last) = rest.split_at(4);
    Some(format!(
        "{first:08x}-{second:04x}-{third:04x}-{fourth}-{last}"
    ))
}

/// Takes what `is_wanted` of the values below `from` into `into`, with the keys that they are in.
fn take(from: &mut Settings, into: &mut Settings, is_wanted: &dyn Fn(&str) -> bool) {
    let values = std::mem::take(&mut from.values);
    for (name, value) in values {
        let to = if is_wanted(name.as_str()) {
            &mut *into
        } else {
            &mut *from
        };
        to.values.insert(name, value);
    }
    for (name, mut below) in std::mem::take(&mut from.keys) {
        let had = !below.values.is_empty() || !below.keys.is_empty();
        let mut other = Settings::default();
        take(&mut below, &mut other, is_wanted);
        let is_empty = |one: &Settings| one.values.is_empty() && one.keys.is_empty();
        if !is_empty(&other) {
            into.keys.insert(name.clone(), other);
        }
        if !had || !is_empty(&below) {
            from.keys.insert(name, below);
        }
    }
}

/// Takes the drivers that a start does not need out of the settings `system`, and gives the file of those.
pub fn apart(system: &mut Settings) -> Settings {
    let mut drivers = Settings::default();
    if system.at(ALL).is_none() {
        return drivers;
    }
    let all = system.key(ALL);
    let rest = drivers.key(ALL);
    // The form that these lists have, as both files say it.
    for (name, number) in [("Version", 0x0A00_0000), ("SchemaVersion", 0x0001_0000)] {
        for one in [&mut *all, &mut *rest] {
            one.number(name, number);
        }
    }
    let mut later = HashSet::new();
    let packages = std::mem::take(&mut all.key(PACKAGES).keys);
    for (name, package) in packages {
        let class = package.value("Version").and_then(|(_, bytes)| class(bytes));
        let is_first = class.is_none_or(|class| FIRST.contains(&&*class));
        let file = package
            .value("")
            .map(|(_, bytes)| dsw_nt::bytes::wide(bytes));
        let of = if is_first { &mut *all } else { &mut *rest };
        of.key(PACKAGES).keys.insert(name, package);
        if let Some(file) = file.filter(|_| !is_first) {
            later.insert(file.trim_end_matches('\0').to_lowercase());
        }
    }
    let is_later = |name: &str| later.contains(&name.to_lowercase());
    for (name, file) in std::mem::take(&mut all.key(FILES).keys) {
        let of = if is_later(name.as_str()) {
            &mut *rest
        } else {
            &mut *all
        };
        of.key(FILES).keys.insert(name, file);
    }
    take(all.key(DEVICES), rest.key(DEVICES), &is_later);
    drivers
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsw_nt::settings::BYTES;

    #[test]
    fn w_fr4_the_drivers_that_a_start_does_not_need_are_in_a_file_of_their_own() {
        let mut system = Settings::default();
        system.key("Select").number("Current", 1);
        // Of the system's own devices, and of what is played on.
        let classes = [
            ("volmgr", [0x7D, 0xE9, 0x36, 0x4D]),
            ("wave", [0x6C, 0xE9, 0x36, 0x4D]),
        ];
        for (name, first) in classes {
            let mut version = vec![0xFF, 0xFF, 9, 0, 0, 0, 0, 0];
            version.extend(first);
            version.extend([
                0x25, 0xE3, 0xCE, 0x11, 0xBF, 0xC1, 8, 0, 0x2B, 0xE1, 3, 0x18,
            ]);
            version.extend([0; 24]);
            let all = system.key(ALL);
            let package = all.key(&format!(r"{PACKAGES}\{name}.inf_amd64_1"));
            package.set("Version", BYTES, version);
            package.text("", &format!("{name}.inf"));
            package.key("Configurations");
            all.key(&format!(r"{FILES}\{name}.inf"))
                .text("Active", name);
            for device in [name, "both"] {
                let device = all.key(&format!(r"{DEVICES}\Root\{device}"));
                device.set(&format!("{name}.inf"), BYTES, vec![1]);
            }
        }
        let drivers = apart(&mut system);
        let has = |of: &Settings, path: &str| of.at(&format!(r"{ALL}\{path}")).is_some();
        for (of, own, other) in [(&system, "volmgr", "wave"), (&drivers, "wave", "volmgr")] {
            assert!(has(
                of,
                &format!(r"{PACKAGES}\{own}.inf_amd64_1\Configurations")
            ));
            assert!(has(of, &format!(r"{FILES}\{own}.inf")));
            assert!(has(of, &format!(r"{DEVICES}\Root\{own}")));
            for list in [PACKAGES, FILES, DEVICES] {
                let more = match list {
                    PACKAGES => ".inf_amd64_1",
                    FILES => ".inf",
                    _ => "",
                };
                let more = format!("{other}{more}");
                let path = if list == DEVICES {
                    format!(r"{list}\Root\{more}")
                } else {
                    format!(r"{list}\{more}")
                };
                assert!(!has(of, &path), "{path}");
            }
            let both = of.at(&format!(r"{ALL}\{DEVICES}\Root\both")).unwrap();
            assert_eq!(both.values.len(), 1);
            assert!(both.value(&format!("{own}.inf")).is_some());
            assert!(of.at(ALL).unwrap().value("SchemaVersion").is_some());
        }
        assert!(system.at("Select").is_some() && drivers.at("Select").is_none());
        assert!(apart(&mut Settings::default()).keys.is_empty());
    }
}
