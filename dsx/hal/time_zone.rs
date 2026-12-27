//! The host's time zone, which a guest's clock is shown in: by the name that the IANA database has it by, such as
//! `Asia/Seoul`.
//!
//! The host says when it changed; nothing asks it on a timer. How it is asked is its own (`time_zone.mingw.rs`,
//! `time_zone.linux.rs`, `time_zone.macos.rs`).

use std::sync::{Arc, Mutex, PoisonError};

#[cfg(windows)]
#[path = "time_zone.mingw.rs"]
mod host;
#[cfg(target_os = "linux")]
#[path = "time_zone.linux.rs"]
mod host;
#[cfg(target_os = "macos")]
#[path = "time_zone.macos.rs"]
mod host;
#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
mod host {
    //! No guest process runs on these hosts yet, so nobody asks.
    pub(super) struct Watch;

    impl Watch {
        pub(super) fn new(_: Box<dyn Fn() + Send + Sync>) -> std::io::Result<Self> {
            Ok(Self)
        }
    }

    pub(super) fn now() -> Option<String> {
        None
    }
}

/// The names that CLDR has kept from before, and those that the database has today. Windows' own library gives the
/// first ones, which a distribution may have in a package that nobody installed, and one older than a name has only the
/// first. They are the `iana` names of CLDR's `common/bcp47/timezone.xml`.
const RENAMED: [(&str, &str); 19] = [
    ("Africa/Asmera", "Africa/Asmara"),
    ("America/Buenos_Aires", "America/Argentina/Buenos_Aires"),
    ("America/Catamarca", "America/Argentina/Catamarca"),
    ("America/Coral_Harbour", "America/Atikokan"),
    ("America/Cordoba", "America/Argentina/Cordoba"),
    ("America/Godthab", "America/Nuuk"),
    ("America/Indianapolis", "America/Indiana/Indianapolis"),
    ("America/Jujuy", "America/Argentina/Jujuy"),
    ("America/Louisville", "America/Kentucky/Louisville"),
    ("America/Mendoza", "America/Argentina/Mendoza"),
    ("Asia/Calcutta", "Asia/Kolkata"),
    ("Asia/Katmandu", "Asia/Kathmandu"),
    ("Asia/Rangoon", "Asia/Yangon"),
    ("Asia/Saigon", "Asia/Ho_Chi_Minh"),
    ("Atlantic/Faeroe", "Atlantic/Faroe"),
    ("Europe/Kiev", "Europe/Kyiv"),
    ("Pacific/Enderbury", "Pacific/Kanton"),
    ("Pacific/Ponape", "Pacific/Pohnpei"),
    ("Pacific/Truk", "Pacific/Chuuk"),
];

/// The most bytes of a name.
const LONGEST: usize = 64;

/// Whether `name` reads as a time zone's: letters, digits and `/_+-`, such as `America/Argentina/Buenos_Aires` or
/// `Etc/GMT+9`. It leads out of no folder.
pub fn is_name(name: &str) -> bool {
    let letter = |byte: u8| byte.is_ascii_alphanumeric() || b"/_+-".contains(&byte);
    name.len() <= LONGEST
        && name.split('/').all(|part| !part.is_empty())
        && name.bytes().all(letter)
}

/// The names of the time zone `name`: the one it has today, and the one it had before if that was another.
pub fn names(name: &str) -> Vec<String> {
    let pair = RENAMED
        .iter()
        .find(|(old, new)| [*old, *new].contains(&name));
    match pair {
        Some((old, new)) => vec![(*new).to_owned(), (*old).to_owned()],
        None => vec![name.to_owned()],
    }
}

/// The host's time zone by the name it has today. `None` when the host has none by such a name.
pub fn now() -> Option<String> {
    let name = host::now().filter(|name| is_name(name))?;
    names(&name).into_iter().next()
}

/// Follows the host's time zone until it is dropped.
pub struct Follow {
    /// `None` when the host tells of no change.
    _watch: Option<host::Watch>,
}

impl Follow {
    /// Calls `told` with the host's time zone before this returns, if it has one, and each time that it is another than
    /// before, on a thread of the host's.
    pub fn new(told: impl FnMut(&str) + Send + 'static) -> Self {
        Self::of(host::Watch::new, now, told)
    }
}

impl Follow {
    fn of(
        watch: impl FnOnce(Box<dyn Fn() + Send + Sync>) -> std::io::Result<host::Watch>,
        now: impl Fn() -> Option<String> + Send + Sync + 'static,
        told: impl FnMut(&str) + Send + 'static,
    ) -> Self {
        let last = Mutex::new((None::<String>, told));
        let look = Arc::new(move || {
            // One at a time, so that what was told last is what the host has.
            let mut last = last.lock().unwrap_or_else(PoisonError::into_inner);
            let (known, told) = &mut *last;
            if let Some(found) = now().filter(|found| known.as_ref() != Some(found)) {
                told(&found);
                *known = Some(found);
            }
        });
        // Before the first look, so that no change is missed.
        let again = Arc::clone(&look);
        let watch = watch(Box::new(move || again()))
            .inspect_err(|why| eprintln!("the host's time zone is not followed: {why}"))
            .ok();
        look();
        Self { _watch: watch }
    }
}

/// The name in where the link of the system's time zone leads, or in the file that some have beside it.
#[cfg(any(target_os = "linux", target_os = "macos"))]
fn of_link(link: &std::path::Path) -> Option<String> {
    let leads = std::fs::read_link(link).ok()?;
    let (_, name) = leads.to_str()?.rsplit_once("zoneinfo/")?;
    Some(name.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    #[test]
    fn l_fr1_a_time_zone_has_its_name_of_today_and_the_one_from_before() {
        for zone in ["Asia/Kolkata", "Asia/Calcutta"] {
            assert_eq!(names(zone), ["Asia/Kolkata", "Asia/Calcutta"]);
        }
        assert_eq!(names("Asia/Seoul"), ["Asia/Seoul"]);
        assert!(RENAMED
            .iter()
            .all(|(old, new)| is_name(old) && is_name(new)));
        for good in ["UTC", "Etc/GMT+9", "America/Port-au-Prince"] {
            assert!(is_name(good), "{good}");
        }
        for bad in [
            "",
            "/etc/passwd",
            "../passwd",
            "Asia//Seoul",
            "Asia/",
            "a b",
            "Asia/Seoul\n",
        ] {
            assert!(!is_name(bad), "{bad:?}");
        }
    }

    #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
    #[test]
    fn l_fr1_a_change_of_the_hosts_time_zone_is_told_once_and_nothing_else_is() {
        let zone = Arc::new(Mutex::new(None));
        let (tell, told) = mpsc::channel();
        let changed = Arc::new(Mutex::new(None));
        let (set, own) = (Arc::clone(&zone), Arc::clone(&changed));
        let _follow = Follow::of(
            move |changed| {
                *own.lock().unwrap() = Some(changed);
                Err(std::io::Error::other("a test's"))
            },
            move || zone.lock().unwrap().clone(),
            move |name| tell.send(name.to_owned()).unwrap(),
        );
        let change = |name: Option<&str>| {
            *set.lock().unwrap() = name.map(str::to_owned);
            (changed.lock().unwrap().as_ref().unwrap())();
            told.try_recv().ok()
        };
        assert!(told.try_recv().is_err(), "it has none yet");
        assert_eq!(change(Some("Asia/Seoul")).as_deref(), Some("Asia/Seoul"));
        assert_eq!(change(Some("Asia/Seoul")), None);
        // None is no time zone to go by.
        assert_eq!(change(None), None);
        assert_eq!(change(Some("Asia/Seoul")), None);
        assert_eq!(change(Some("Europe/Kyiv")).as_deref(), Some("Europe/Kyiv"));
    }

    #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
    #[test]
    fn l_fr1_the_host_says_its_time_zone() {
        // Which it is depends on the computer, and one of Linux may have none. That it is watched does not.
        if let Some(name) = now() {
            assert!(is_name(&name), "{name}");
        }
        #[cfg(windows)]
        assert!(now().is_some());
        assert!(host::Watch::new(Box::new(|| ())).is_ok());
    }
}
