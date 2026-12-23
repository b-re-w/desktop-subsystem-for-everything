//! The command a `.desktop` file runs: its `Exec` value split into arguments as the desktop entry
//! specification says, with its field codes filled in. No shell reads any of it.

use dsl_integration_protocol::localized;
use dsx_base::desktop_entry::{group, unescape};

/// What is opened with an app.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    /// An absolute path in the distribution.
    File(String),
    Url(String),
}

impl Target {
    /// `text` as the host sent it: a URL has a scheme, and anything else is a path.
    pub fn parse(text: &str) -> Option<Target> {
        if text.starts_with('/') {
            return Some(Target::File(text.to_owned()));
        }
        let (scheme, _) = text.split_once(':')?;
        let is_scheme = scheme.starts_with(|c: char| c.is_ascii_alphabetic())
            && scheme
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || b"+-.".contains(&byte));
        is_scheme.then(|| match file_of_url(text) {
            Some(path) => Target::File(path),
            None => Target::Url(text.to_owned()),
        })
    }

    fn path(&self) -> Option<&str> {
        match self {
            Target::File(path) => Some(path),
            Target::Url(_) => None,
        }
    }

    pub fn url(&self) -> String {
        match self {
            Target::Url(url) => url.clone(),
            Target::File(path) => {
                let mut url = String::from("file://");
                for byte in path.bytes() {
                    if byte.is_ascii_alphanumeric() || b"/-_.~".contains(&byte) {
                        url.push(byte as char);
                    } else {
                        url.push_str(&format!("%{byte:02X}"));
                    }
                }
                url
            }
        }
    }
}

/// The path of a `file:` URL of this computer.
fn file_of_url(url: &str) -> Option<String> {
    let rest = url.strip_prefix("file://")?;
    let path = rest.strip_prefix("localhost").unwrap_or(rest);
    if !path.starts_with('/') {
        return None;
    }
    let mut bytes = Vec::with_capacity(path.len());
    let mut left = path.bytes();
    while let Some(byte) = left.next() {
        if byte != b'%' {
            bytes.push(byte);
            continue;
        }
        let digits = [left.next()?, left.next()?];
        let digits = std::str::from_utf8(&digits).ok()?;
        bytes.push(u8::from_str_radix(digits, 16).ok()?);
    }
    String::from_utf8(bytes).ok()
}

/// Splits a command into arguments: at spaces, except inside double quotes, where a backslash
/// keeps the character after it.
fn split(command: &str) -> Result<Vec<String>, String> {
    let mut arguments = Vec::new();
    let mut argument: Option<String> = None;
    let mut chars = command.chars();
    while let Some(c) = chars.next() {
        match c {
            ' ' | '\t' | '\n' => arguments.extend(argument.take()),
            '"' => {
                let argument = argument.get_or_insert_default();
                loop {
                    match chars.next() {
                        Some('"') => break,
                        Some('\\') => argument.extend(chars.next()),
                        Some(c) => argument.push(c),
                        None => return Err("its command has a quote that does not end".into()),
                    }
                }
            }
            // Outside quotes the specification has no escapes, and many entries use them.
            '\\' => argument.get_or_insert_default().extend(chars.next()),
            c => argument.get_or_insert_default().push(c),
        }
    }
    arguments.extend(argument);
    if arguments.is_empty() {
        return Err("it has no command".into());
    }
    Ok(arguments)
}

/// The command lines that open `targets` with the entry `text` at `path`: one, or one for each
/// target when the app takes a single one. `action` is one of its actions, or empty.
pub fn commands(
    text: &str,
    path: &str,
    action: &str,
    targets: &[Target],
    language: &str,
) -> Result<Vec<Vec<String>>, String> {
    let from = if action.is_empty() {
        "Desktop Entry".to_owned()
    } else {
        format!("Desktop Action {action}")
    };
    let value = |group_name: &str, key: &str| {
        group(text, group_name)
            .find(|(name, _)| *name == key)
            .map(|(_, value)| unescape(value))
    };
    let command = value(&from, "Exec").ok_or("it has no command")?;
    let arguments = split(&command)?;
    let icon = value("Desktop Entry", "Icon").unwrap_or_default();
    let names: Vec<_> = group(text, "Desktop Entry")
        .filter_map(|(key, value)| {
            let language = match key.strip_prefix("Name")? {
                "" => "",
                rest => rest.strip_prefix('[')?.strip_suffix(']')?,
            };
            Some(dsl_integration_protocol::Localized {
                language: language.into(),
                text: unescape(value),
            })
        })
        .collect();
    let name = localized(&names, language);
    let has = |codes: [&str; 2]| {
        let mut codes = codes.iter();
        codes.any(|code| arguments.iter().any(|argument| argument.contains(code)))
    };
    // `%f` and `%u` take one each time the app starts; `%F` and `%U` take all.
    let runs: Vec<&[Target]> = if targets.len() > 1 && has(["%f", "%u"]) && !has(["%F", "%U"]) {
        targets.chunks(1).collect()
    } else {
        vec![targets]
    };
    Ok(runs
        .into_iter()
        .map(|targets| {
            let mut line = Vec::new();
            for argument in &arguments {
                match argument.as_str() {
                    "%F" => line.extend(targets.iter().filter_map(Target::path).map(str::to_owned)),
                    "%U" => line.extend(targets.iter().map(Target::url)),
                    "%i" if !icon.is_empty() => line.extend(["--icon".to_owned(), icon.clone()]),
                    "%i" => {}
                    argument => {
                        let filled = fill(argument, targets, name, path);
                        // A code with nothing for it is no argument at all.
                        if !filled.is_empty() || !argument.starts_with('%') {
                            line.push(filled);
                        }
                    }
                }
            }
            line
        })
        .collect())
}

/// Fills the codes inside one argument.
fn fill(argument: &str, targets: &[Target], name: &str, path: &str) -> String {
    let mut filled = String::new();
    let mut chars = argument.chars();
    while let Some(c) = chars.next() {
        if c != '%' {
            filled.push(c);
            continue;
        }
        let first = targets.first();
        match chars.next() {
            Some('%') => filled.push('%'),
            Some('f' | 'F') => filled.push_str(first.and_then(Target::path).unwrap_or("")),
            Some('u' | 'U') => filled.push_str(&first.map(Target::url).unwrap_or_default()),
            Some('c') => filled.push_str(name),
            Some('k') => filled.push_str(path),
            // The specification's old codes, which stand for nothing now.
            _ => {}
        }
    }
    filled
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(exec: &str, targets: &[&str]) -> Vec<Vec<String>> {
        let text = format!("[Desktop Entry]\nName=App\nName[ko]=앱\nIcon=app\nExec={exec}\n");
        let targets: Vec<Target> = (targets.iter())
            .map(|text| Target::parse(text).unwrap())
            .collect();
        commands(
            &text,
            "/usr/share/applications/a.desktop",
            "",
            &targets,
            "ko",
        )
        .unwrap()
    }

    #[test]
    fn lfr5_an_app_opens_without_anything() {
        assert_eq!(run("editor %U", &[]), [["editor"]]);
        assert_eq!(run("editor --file=%f", &[]), [["editor", "--file="]]);
        assert_eq!(
            run("a %i -n %c %k 100%%", &[]),
            [[
                "a",
                "--icon",
                "app",
                "-n",
                "앱",
                "/usr/share/applications/a.desktop",
                "100%"
            ]]
        );
    }

    #[test]
    fn lfr5_files_are_opened_together_or_one_by_one_as_the_app_says() {
        let files = ["/mnt/c/a b.txt", "file:///home/me/%ED%95%9C.txt"];
        assert_eq!(
            run("editor %F", &files),
            [["editor", "/mnt/c/a b.txt", "/home/me/한.txt"]]
        );
        assert_eq!(
            run("editor %f", &files),
            [["editor", "/mnt/c/a b.txt"], ["editor", "/home/me/한.txt"]]
        );
        assert_eq!(
            run("editor %U", &["/mnt/c/a b.txt", "https://example.org/?a=1"]),
            [[
                "editor",
                "file:///mnt/c/a%20b.txt",
                "https://example.org/?a=1"
            ]]
        );
        // A program that takes paths is not handed a URL.
        assert_eq!(run("editor %F", &["https://example.org"]), [["editor"]]);
    }

    #[test]
    fn lfr5_quotes_hold_an_argument_together_and_no_shell_reads_it() {
        assert_eq!(
            run(r#"sh -c "echo \\"$HOME\\"; ls" x"#, &[]),
            [["sh", "-c", "echo \"$HOME\"; ls", "x"]]
        );
        assert_eq!(run("a $(id) ;b", &[]), [["a", "$(id)", ";b"]]);
        let text = "[Desktop Entry]\nExec=a \"b\n";
        assert!(commands(text, "", "", &[], "").is_err());
    }

    #[test]
    fn lfr5_an_action_has_its_own_command() {
        let text = "[Desktop Entry]\nExec=a\n[Desktop Action new]\nExec=a --new\n";
        assert_eq!(
            commands(text, "", "new", &[], "").unwrap(),
            [["a", "--new"]]
        );
        assert!(commands(text, "", "other", &[], "").is_err());
    }

    #[test]
    fn lfr5_what_is_neither_a_path_nor_a_url_is_not_opened() {
        assert_eq!(Target::parse("relative"), None);
        assert_eq!(Target::parse("-rf"), None);
        assert!(matches!(
            Target::parse("mailto:a@b.c"),
            Some(Target::Url(_))
        ));
    }
}
