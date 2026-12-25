//! Paths compared as Windows does: without regard to case, and whole name by whole name.

/// Whether two names are the same to the file system and the registry.
pub fn same(a: &str, b: &str) -> bool {
    let (mut a, mut b) = (a.chars(), b.chars());
    loop {
        match (a.next(), b.next()) {
            (None, None) => return true,
            (Some(a), Some(b)) if a == b || upper(a) == upper(b) => {}
            _ => return false,
        }
    }
}

/// Windows changes one character for one: a letter whose capital is written with two stays.
fn upper(letter: char) -> char {
    let mut capitals = letter.to_uppercase();
    match (capitals.next(), capitals.next()) {
        (Some(capital), None) => capital,
        _ => letter,
    }
}

/// What follows `folder` in `path`, without the separator between them; empty for the folder
/// itself. `None` when `path` is neither the folder nor below it.
pub fn below<'a>(path: &'a str, folder: &str) -> Option<&'a str> {
    let folder = folder.trim_end_matches('\\');
    let mut rest = path.chars();
    for expected in folder.chars() {
        let found = rest.next()?;
        if found != expected && upper(found) != upper(expected) {
            return None;
        }
    }
    let rest = rest.as_str();
    if rest.is_empty() {
        return Some("");
    }
    rest.strip_prefix('\\').map(|rest| rest.trim_matches('\\'))
}

/// `folder` with `rest` below it.
pub fn join(folder: &str, rest: &str) -> String {
    let folder = folder.trim_end_matches('\\');
    if rest.is_empty() {
        folder.to_owned()
    } else {
        format!(r"{folder}\{rest}")
    }
}

/// Whether `rest` is `first` or something below it.
pub fn starts(rest: &str, first: &str) -> bool {
    below(rest, first).is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn w_fr11_a_path_is_below_a_folder_by_whole_names() {
        assert_eq!(
            below(r"C:\Windows\Fonts\a", r"c:\windows"),
            Some(r"Fonts\a")
        );
        assert_eq!(below(r"C:\Windows", r"C:\Windows\"), Some(""));
        assert_eq!(below(r"C:\Windows.old\a", r"C:\Windows"), None);
        assert_eq!(below(r"C:\Win", r"C:\Windows"), None);
        assert_eq!(below(r"C:\사진\Ä", r"c:\사진"), Some("Ä"));
        assert!(same("Äpfel", "äPFEL"));
        // The capital of this letter is two letters, and Windows keeps it as it is.
        assert!(!same("straße", "STRASSE"));
    }
}
