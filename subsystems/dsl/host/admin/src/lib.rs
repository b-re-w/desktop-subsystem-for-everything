//! What DSL has of the core's small service (`dsx_apps::admin`): where it is, and whose the apps are that
//! it makes programs for. DSL's service asks it, its setup registers it and takes away what it made, and
//! `dsl-admin` is it.
#![cfg(all(windows, any(target_arch = "x86_64", target_arch = "aarch64")))]

use std::path::Path;

use dsx_apps::admin::host::Place;
use dsx_apps::admin::is_app_key;
use dsx_apps::programs::rules::AppRules;
use dsx_apps::programs::{self, Subsystem};

/// Where the service is. The setup registers it under this name.
pub const PLACE: Place = Place {
    service: "DslAdmin",
    pipe: r"\\.\pipe\dsl-admin",
    whose: "DSL",
};

/// The programs of the distributions' apps.
pub static DSL: Subsystem = Subsystem {
    mark: "DSL",
    product: "Desktop Subsystem for Linux",
    company: "ThisIsThePy",
    // The release this program belongs to, which the installer's build sets.
    version: match option_env!("DSL_VERSION") {
        Some(version) => version,
        None => env!("CARGO_PKG_VERSION"),
    },
    window: "dsl-app-window.exe",
    process: "dsl-process.exe",
    group: "dsl-app.exe",
    notice: "dsl-notice.exe",
    // The window is told what it shows.
    drawings: None,
    is_app: is_app_key,
    is_asked_under: |_| false,
};

/// The rules of the firewall for them.
pub fn rules() -> AppRules {
    AppRules {
        mark: DSL.mark,
        description: "Whether other computers reach the servers in this Linux app.".to_owned(),
    }
}

/// Removes every user's apps' programs and their rules, as DSL is removed from `folder`. Gives what is left.
pub fn clear(folder: &Path) -> Vec<String> {
    programs::clear(&DSL, folder, &rules())
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsx_apps::admin::app_key;
    use dsx_apps::programs::names::{file_name_within, folder_name};

    #[test]
    fn l_fr28_an_app_of_each_distribution_has_a_folder_and_a_name_that_says_dsl() {
        let keys = ["ubuntu-26.04", "ubuntu-24.04", "ubuntu-26.04+zorin-18-core"]
            .map(|system| app_key(system, "org.gnome.Calculator.desktop"));
        assert!(keys.iter().all(|key| (DSL.is_app)(key)));
        let mut folders = keys.clone().map(|key| folder_name(&key).to_lowercase());
        folders.sort();
        assert!(folders.windows(2).all(|two| two[0] != two[1]));
        assert_eq!(
            file_name_within(DSL.mark, &keys[0], "계산기", 80),
            "계산기 (DSL)"
        );
    }
}
