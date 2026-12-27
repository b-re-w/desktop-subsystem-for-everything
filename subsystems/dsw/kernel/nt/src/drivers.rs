//! The drivers that are there before the kernel can read a disk: which ones, by the system's settings, and in which
//! order. A loader reads them all, also those of devices that this computer has not, and the kernel begins those that
//! it needs.
//!
//! The order is the documented one: the groups as `ServiceGroupOrder` lists them, then those that it does not list,
//! then drivers of no group; and within a group by the tags as `GroupOrderList` lists them, and those without a tag
//! last.

use crate::hive::{Hive, Key};
use crate::settings::TEXTS;

/// Which of the lists that the kernel is handed a driver is in. It begins some before all others.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum List {
    /// Those that look at the others before they begin.
    Early,
    Core,
    CoreExtensions,
    Boot,
}

impl List {
    pub const ALL: [List; 4] = [List::Early, List::Core, List::CoreExtensions, List::Boot];

    /// The field of the loader's block that begins it.
    pub fn field(self) -> &'static str {
        match self {
            List::Early => "EarlyLaunchListHead",
            List::Core => "CoreDriverListHead",
            List::CoreExtensions => "CoreExtensionsDriverListHead",
            List::Boot => "BootDriverListHead",
        }
    }

    /// The names of the groups are the maker's, and say it. That each is for the list of its name is taken from
    /// the names alone.
    fn of(group: &str) -> List {
        let is = |name: &str| group.eq_ignore_ascii_case(name);
        if is("Early-Launch") {
            List::Early
        } else if is("Core") {
            List::Core
        } else if is("Core Platform Extensions") || is("Core Security Extensions") {
            List::CoreExtensions
        } else {
            List::Boot
        }
    }
}

/// A driver that the settings have begin with the kernel.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Driver {
    /// What the settings call it.
    pub service: String,
    /// Its file, below the folder of the system: `System32\drivers\disk.sys`.
    pub path: String,
    pub list: List,
    /// The system is not to start without it.
    pub is_critical: bool,
}

/// The path of a driver's file below the folder of the system. `None` for one elsewhere.
fn below_system(service: &str, said: Option<&str>) -> Option<String> {
    let Some(said) = said.filter(|said| !said.is_empty()) else {
        return Some(format!(r"System32\drivers\{service}.sys"));
    };
    let mut path = said;
    for first in [r"\SystemRoot\", r"%SystemRoot%\"] {
        let head = path.get(..first.len());
        if head.is_some_and(|head| head.eq_ignore_ascii_case(first)) {
            path = &path[first.len()..];
        }
    }
    let is_below = !path.starts_with('\\') && !path.contains([':', '/']);
    let is_below = is_below
        && path
            .split('\\')
            .all(|name| !matches!(name, "" | "." | ".."));
    is_below.then(|| path.to_owned())
}

/// The texts of a list of them.
fn texts(key: Option<Key<'_>>, name: &str) -> Vec<String> {
    let values = key.and_then(|key| key.values()).unwrap_or_default();
    let found = (values.into_iter())
        .find(|(value, kind, _)| value.eq_ignore_ascii_case(name) && *kind == TEXTS);
    let bytes = found.map(|(.., bytes)| bytes).unwrap_or_default();
    let units: Vec<u16> = bytes
        .chunks_exact(2)
        .map(|two| u16::from_le_bytes([two[0], two[1]]))
        .collect();
    let texts = units.split(|unit| *unit == 0);
    texts
        .filter(|text| !text.is_empty())
        .map(String::from_utf16_lossy)
        .collect()
}

/// The drivers that `settings` have begin with the kernel, in the order in which they do, by the set of settings whose
/// path is `set`. The one of `file_system` is among them as well: the settings leave it for later, and a loader knows that
/// nothing can be read from the disk before.
pub fn first(settings: &Hive<'_>, set: &str, file_system: Option<&str>) -> Vec<Driver> {
    /// The kinds of services that are drivers: of devices, of file systems, and what knows file systems.
    const DRIVERS: u32 = 1 | 2 | 8;
    const WITH_THE_KERNEL: u32 = 0;
    const CRITICAL: u32 = 3;
    let groups = settings.key(&format!(r"{set}\Control\ServiceGroupOrder"));
    let groups = texts(groups, "List");
    let tags = settings.key(&format!(r"{set}\Control\GroupOrderList"));
    let tags = tags.and_then(|key| key.values()).unwrap_or_default();
    // A count, and the tags in their order.
    let tags_of = |group: &str| -> Vec<u32> {
        let mut found = tags
            .iter()
            .filter(|(name, ..)| name.eq_ignore_ascii_case(group));
        let bytes = found.next().map(|(.., bytes)| &**bytes).unwrap_or_default();
        let words = bytes.chunks_exact(4).skip(1);
        words
            .map(|word| u32::from_le_bytes([word[0], word[1], word[2], word[3]]))
            .collect()
    };
    let services = settings.key(&format!(r"{set}\Services"));
    let services = services.and_then(|key| key.keys()).unwrap_or_default();
    let mut found: Vec<((usize, usize, u32), Driver)> = Vec::new();
    for one in services {
        let is_driver = one.number("Type").is_some_and(|kind| kind & DRIVERS != 0);
        let service = one.name();
        let is_file_system = file_system.is_some_and(|it| it.eq_ignore_ascii_case(&service));
        let begins = one.number("Start") == Some(WITH_THE_KERNEL) || is_file_system;
        if !is_driver || !begins {
            continue;
        }
        let Some(path) = below_system(&service, one.text("ImagePath").as_deref()) else {
            continue;
        };
        let group = one.text("Group").unwrap_or_default();
        let place = groups
            .iter()
            .position(|one| one.eq_ignore_ascii_case(&group));
        // Behind those that are listed are the others with a group, and then those without.
        let place = place.unwrap_or(groups.len() + usize::from(group.is_empty()));
        let tag = one.number("Tag").filter(|tag| *tag != 0);
        let order = tag.map(|tag| {
            let listed = tags_of(&group).iter().position(|one| *one == tag);
            // Where nobody lists them, the numbers are the order.
            (listed.unwrap_or(usize::MAX - 1), tag)
        });
        let (listed, tag) = order.unwrap_or((usize::MAX, 0));
        let driver = Driver {
            service,
            path,
            list: List::of(&group),
            is_critical: is_file_system || one.number("ErrorControl") == Some(CRITICAL),
        };
        found.push(((place, listed, tag), driver));
    }
    // Those of one place stay as the settings have them.
    found.sort_by_key(|(order, _)| *order);
    found.into_iter().map(|(_, driver)| driver).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::{wide, Settings, BYTES};

    const SET: &str = "ControlSet001";

    /// Adds a driver, by its name, its group and its tag.
    fn add(all: &mut Settings, name: &str, group: &str, tag: u32) {
        let key = all.key(&format!(r"{SET}\Services\{name}"));
        key.number("Type", 1);
        key.number("Start", 0);
        key.number("ErrorControl", 1);
        if !group.is_empty() {
            key.text("Group", group);
        }
        if tag != 0 {
            key.number("Tag", tag);
        }
    }

    fn found(all: &Settings) -> Vec<Driver> {
        let file = all.file("SYSTEM");
        first(&Hive::read(&file).unwrap(), SET, None)
    }

    #[test]
    fn w_fr1_drivers_begin_by_their_groups_and_then_by_their_tags() {
        let mut all = Settings::default();
        let list = ["Second", "Core", "First"]
            .iter()
            .flat_map(|name| wide(name));
        let list = list.chain([0, 0]).collect();
        let order = all.key(&format!(r"{SET}\Control\ServiceGroupOrder"));
        order.set("List", TEXTS, list);
        let tags = [2u32, 7, 3]
            .iter()
            .flat_map(|tag| tag.to_le_bytes())
            .collect();
        let order = all.key(&format!(r"{SET}\Control\GroupOrderList"));
        order.set("first", BYTES, tags);
        for (name, group, tag) in [
            ("alone", "", 0),
            ("another", "Unlisted", 0),
            ("f-none", "First", 0),
            ("f-other", "First", 9),
            ("f-three", "First", 3),
            ("f-seven", "FIRST", 7),
            ("c-two", "Core", 2),
            ("c-one", "Core", 1),
            ("s", "Second", 0),
        ] {
            add(&mut all, name, group, tag);
        }
        // One that begins later, and a program.
        add(&mut all, "later", "First", 7);
        all.key(&format!(r"{SET}\Services\later"))
            .number("Start", 1);
        add(&mut all, "program", "First", 7);
        all.key(&format!(r"{SET}\Services\program"))
            .number("Type", 0x20);
        let drivers = found(&all);
        let names: Vec<_> = drivers.iter().map(|one| &*one.service).collect();
        let expected = [
            "s", "c-one", "c-two", "f-seven", "f-three", "f-other", "f-none", "another", "alone",
        ];
        assert_eq!(names, expected);
        assert_eq!(drivers[1].list, List::Core);
        assert_eq!(drivers[3].list, List::Boot);
    }

    #[test]
    fn w_fr1_a_drivers_file_is_below_the_folder_of_the_system_and_nowhere_else() {
        let path = |said: &str| below_system("own", Some(said));
        let plain = Some(r"System32\drivers\a.sys".to_owned());
        assert_eq!(path(r"System32\drivers\a.sys"), plain);
        assert_eq!(path(r"\systemroot\System32\drivers\a.sys"), plain);
        let none = Some(r"System32\drivers\own.sys".to_owned());
        assert_eq!((below_system("own", None), path("")), (none.clone(), none));
        for elsewhere in [
            r"\??\C:\a.sys",
            r"C:\a.sys",
            r"..\a.sys",
            r"a\..\..\b.sys",
            "a/b",
        ] {
            assert_eq!(path(elsewhere), None, "{elsewhere}");
        }
        let mut all = Settings::default();
        add(&mut all, "own", "", 0);
        let key = all.key(&format!(r"{SET}\Services\own"));
        key.number("ErrorControl", 3);
        assert!(found(&all)[0].is_critical);
        assert!(first(
            &Hive::read(&Settings::default().file("SYSTEM")).unwrap(),
            SET,
            None
        )
        .is_empty());
    }

    #[test]
    fn w_fr8_the_file_system_of_the_disk_begins_with_the_kernel_too() {
        let mut all = Settings::default();
        for (name, start) in [("Ntfs", 3), ("Other", 3)] {
            let service = all.key(&format!(r"{SET}\Services\{name}"));
            service.number("Type", 2);
            service.number("Start", start);
        }
        let file = all.file("SYSTEM");
        let hive = Hive::read(&file).unwrap();
        assert!(first(&hive, SET, None).is_empty());
        let found = first(&hive, SET, Some("NTFS"));
        assert_eq!(found.len(), 1);
        assert_eq!((&*found[0].service, found[0].is_critical), ("Ntfs", true));
    }
}
