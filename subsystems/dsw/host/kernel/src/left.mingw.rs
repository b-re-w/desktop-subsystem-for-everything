//! What a guest that ended left on its disk of how its start went, copied out for whoever looks for why one did not come
//! where it was to. Windows writes down far more of that than anybody outside sees: each program that began, each service
//! that did not, and why somebody was not logged on.

use std::path::Path;

use dsw_nt::disk::{is_first_start, Disk};
use dsw_system::disk::First;

/// The folders below the top of the disk whose files are looked through, and how the names of those that matter end.
const PLACES: [(&str, &[&str]); 4] = [
    (r"Windows\Setup\DSW\", &[".log"]),
    (r"Windows\Panther\", &[".log"]),
    (r"Windows\INF\setupapi", &[".log"]),
    (
        r"Windows\System32\winevt\Logs\",
        &[
            r"\System.evtx",
            r"\Application.evtx",
            r"\Security.evtx",
            "-Winlogon%4Operational.evtx",
            "-LocalSessionManager%4Operational.evtx",
            "-User Profile Service%4Operational.evtx",
            "-GroupPolicy%4Operational.evtx",
            "-AppReadiness%4Admin.evtx",
            "-Diagnostics-Performance%4Operational.evtx",
        ],
    ),
];

/// The name of the copy of the file at `path`, for one that matters.
fn copy_of(path: &str) -> Option<String> {
    let path = path.to_lowercase();
    PLACES
        .iter()
        .any(|(below, ends)| {
            path.starts_with(&below.to_lowercase())
                && ends.iter().any(|end| path.ends_with(&end.to_lowercase()))
        })
        .then(|| path.rsplit('\\').next().unwrap_or(&path).replace('%', "_"))
}

/// Copies what `disk` has into `folder`, and says what the next start is.
pub fn keep(disk: &First, folder: &Path) -> Result<(), String> {
    let failed = |path: &Path, why: std::io::Error| format!("{}: {why}", path.display());
    std::fs::create_dir_all(folder).map_err(|why| failed(folder, why))?;
    let files = disk.files();
    let files = files.map_err(|why| format!("the guest's disk: {why}"))?;
    for one in files.iter().filter(|one| !one.is_folder) {
        let Some(name) = copy_of(&one.path) else {
            continue;
        };
        // One that the guest was in the middle of says nothing of the others.
        match disk.take(one) {
            Ok(bytes) => {
                let path = folder.join(name);
                std::fs::write(&path, &bytes).map_err(|why| failed(&path, why))?;
                println!("it left {}, {} bytes", one.path, bytes.len());
            }
            Err(why) => println!("it left {}, which cannot be read: {why}", one.path),
        }
    }
    match disk.settings() {
        Some(Ok(settings)) => println!(
            "the next start is {}",
            match is_first_start(&settings)? {
                true => "a first one again",
                false => "an ordinary one",
            }
        ),
        Some(Err(why)) => println!("its settings: {why}"),
        None => {}
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn w_fr8_what_a_guest_wrote_of_its_start_is_copied_and_nothing_of_the_system_is() {
        let copy = |path: &str| copy_of(path);
        assert_eq!(
            copy(r"Windows\Setup\DSW\first.log").as_deref(),
            Some("first.log")
        );
        let logs = r"Windows\System32\winevt\Logs";
        assert_eq!(
            copy(&format!(r"{logs}\System.evtx")).as_deref(),
            Some("system.evtx")
        );
        let winlogon = format!(r"{logs}\Microsoft-Windows-Winlogon%4Operational.evtx");
        assert_eq!(
            copy(&winlogon).as_deref(),
            Some("microsoft-windows-winlogon_4operational.evtx")
        );
        for other in [
            r"Windows\System32\config\SAM",
            r"Windows\System32\winlogon.exe",
            r"Windows\Setup\DSW\first.reg",
            r"Users\me\System.evtx",
        ] {
            assert_eq!(copy(other), None, "{other}");
        }
    }
}
