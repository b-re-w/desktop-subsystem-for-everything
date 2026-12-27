//! How the host's taskbar and start menu tell an app's windows from others: by an identifier each
//! window and each entry has. Without one of the sandbox's own, an app that is on the host as well
//! would share its button there, and its name.

/// The longest identifier the host takes.
const LONGEST: usize = 128;

/// The identifier of the program or the windows that `app` itself calls `own`.
pub fn window_id(app: &str, own: &str) -> String {
    let mut id = format!("{app}.");
    if own.starts_with(&id) {
        return own.to_owned();
    }
    let kept = |letter: char| letter.is_alphanumeric() || ".-_!".contains(letter);
    id.extend(
        own.chars()
            .map(|letter| if kept(letter) { letter } else { '-' }),
    );
    id.chars().take(LONGEST).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn x_fr12_an_apps_windows_have_an_identifier_of_the_sandboxs_own() {
        let id = window_id("DSW.app", "Company.App 2");
        assert_eq!(id, "DSW.app.Company.App-2");
        assert_eq!(window_id("DSW.app", &id), id);
        assert_eq!(window_id("DSW.app", &"a".repeat(200)).len(), LONGEST);
        assert_ne!(window_id("DSW.app-2", "a"), window_id("DSW.app", "a"));
    }
}
