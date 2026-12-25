//! Windows: a JSON fragment in the user's own folder of them, since distributions are one user's.
//! <https://learn.microsoft.com/windows/terminal/json-fragment-extensions>

use std::path::Path;

use dsx_base::user_folders::{own_folder, UserFolder};
use dsx_files::file_write::replace_if_changed;
use dsx_process::terminal::host::{fragment_folder_in, remove_in, write_in, FRAGMENT_FILE};
use dsx_process::terminal::{fragment_json, profile, NameBegins, TerminalProfile};

use crate::distros::display_name;

/// DSL's name in a profile, and the folder of its fragment. A removal of DSL knows it too.
const PRODUCT: &str = "DSL";

/// A picture beside the fragment, which is where the terminal looks for it from its version 1.24
/// on. An older one shows its own.
const ICON: &str = "dsl.png";
const PICTURE: &[u8] = include_bytes!("../../packaging/windows/setup-ui/assets/logo.png");

pub fn follow(ids: &[String]) -> Result<(), String> {
    let own = std::env::current_exe().map_err(|why| why.to_string())?;
    let folder = fragment_folder_in(&own_folder(UserFolder::LocalAppData)?, PRODUCT);
    follow_in(&folder, &own.with_file_name("dsl.exe"), ids)
}

fn follow_in(folder: &Path, dsl: &Path, ids: &[String]) -> Result<(), String> {
    if ids.is_empty() {
        return remove_in(folder);
    }
    let profiles: Vec<TerminalProfile> = ids.iter().map(|id| of(dsl, id)).collect();
    let before = std::fs::read_to_string(folder.join(FRAGMENT_FILE));
    if before.is_ok_and(|before| before == fragment_json(&profiles)) {
        return Ok(());
    }
    // The picture first: a terminal that starts now reads the fragment as soon as it is there.
    let at = |why: std::io::Error| format!("{}: {why}", folder.display());
    std::fs::create_dir_all(folder).map_err(at)?;
    replace_if_changed(&folder.join(ICON), PICTURE, "new").map_err(at)?;
    write_in(folder, &profiles)
}

fn of(dsl: &Path, id: &str) -> TerminalProfile {
    let command = [&*dsl.to_string_lossy(), "shell", "-d", id, "--cd", "~"];
    profile(
        NameBegins::Label,
        PRODUCT,
        &display_name(id),
        command.map(str::to_owned).into(),
        ICON,
        "%USERPROFILE%",
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn l_fr6_each_distribution_has_a_profile_until_it_is_removed() {
        let folder = std::env::temp_dir().join(format!("dsl-profiles-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        let dsl = Path::new(r"C:\Program Files\DSL\dsl.exe");
        let names = |ids: &[&str]| {
            let ids: Vec<String> = ids.iter().map(|id| (*id).to_owned()).collect();
            follow_in(&folder, dsl, &ids).unwrap();
            let Ok(text) = std::fs::read(folder.join(FRAGMENT_FILE)) else {
                return Vec::new();
            };
            let fragment: serde_json::Value = serde_json::from_slice(&text).unwrap();
            let profiles = fragment["profiles"].as_array().unwrap().clone();
            profiles
                .iter()
                .map(|one| one["name"].as_str().unwrap().to_owned())
                .collect::<Vec<_>>()
        };
        let named = |id| format!("{} (DSL)", display_name(id));
        let (ubuntu, zorin) = (named("ubuntu-24.04"), named("zorin-18-core"));
        assert!(ubuntu.starts_with("Ubuntu"), "{ubuntu}");
        assert_eq!(names(&["ubuntu-24.04"]), [ubuntu.clone()]);
        assert!(folder.join(ICON).is_file());
        assert_eq!(
            names(&["ubuntu-24.04", "zorin-18-core"]),
            [ubuntu, zorin.clone()]
        );
        assert_eq!(names(&["zorin-18-core"]), [zorin]);
        assert!(names(&[]).is_empty());
        assert!(!folder.exists());
    }

    #[test]
    fn l_fr6_a_profile_opens_its_own_distribution_in_the_home() {
        let made = of(Path::new(r"C:\Program Files\DSL\dsl.exe"), "ubuntu-24.04");
        assert_eq!(
            dsx_process::terminal::command_line(&made.command),
            r#""C:\Program Files\DSL\dsl.exe" shell -d ubuntu-24.04 --cd ~"#
        );
    }
}
