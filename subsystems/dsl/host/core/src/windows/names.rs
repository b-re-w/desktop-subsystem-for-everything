//! What the host calls the windows of the distributions' apps.

use dsx_base::sandbox::{app_name, System};

/// The title the host shows for a window an app calls `title`: on a host of the guest's own
/// system it says which of the two the app is.
pub fn title(title: &str) -> String {
    app_name(title, System::Linux.is_sandbox_on(System::host()))
}

/// The name the host groups the windows of an app by, which its entry in the host's list of
/// apps has too: `dsl.<distribution>.<app>`. The same app of two distributions is two apps.
pub fn app_id(distribution: &str, app: &str) -> String {
    let distribution: String = distribution
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    format!("dsl.{distribution}.{app}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lfr4_one_app_of_two_distributions_is_two_apps_of_the_host() {
        assert_eq!(
            app_id("ubuntu-24.04", "org.gnome.gedit"),
            "dsl.ubuntu-24-04.org.gnome.gedit"
        );
        assert_ne!(app_id("mint", "code"), app_id("ubuntu", "code"));
    }

    #[test]
    fn xfr12_a_window_says_it_is_the_sandboxs_only_on_a_host_of_its_own_system() {
        let shown = title("Text Editor");
        if cfg!(target_os = "linux") {
            assert_eq!(shown, "Text Editor (Sandbox)");
        } else {
            assert_eq!(shown, "Text Editor");
        }
    }
}
