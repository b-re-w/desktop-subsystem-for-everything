//! The formats of what crosses the clipboard and drags, between the names Wayland and X11 apps
//! give them and the ones the host knows.

/// Text as the host has it.
pub const TEXT: &str = "text/plain;charset=utf-8";
/// Files, as a list of their addresses.
pub const FILES: &str = "text/uri-list";

/// The other names an app may ask for the same text by.
const TEXT_NAMES: [&str; 5] = ["text/plain", "UTF8_STRING", "STRING", "TEXT", TEXT];

/// Names that are no content but the window system's own.
const NOT_CONTENT: [&str; 6] = [
    "TARGETS",
    "TIMESTAMP",
    "MULTIPLE",
    "SAVE_TARGETS",
    "DELETE",
    "ATOM_PAIR",
];

/// The formats the host is offered for what an app copied: text once under the host's name for
/// it, then the app's own in their order.
pub fn for_host(offered: &[String]) -> Vec<String> {
    let mut formats: Vec<String> = Vec::with_capacity(offered.len());
    for name in offered {
        let name = if TEXT_NAMES.contains(&name.as_str()) {
            TEXT
        } else if NOT_CONTENT.contains(&name.as_str()) || !name.contains('/') {
            continue;
        } else {
            name
        };
        if !formats.iter().any(|format| format == name) {
            formats.push(name.to_owned());
        }
    }
    formats
}

/// The formats an app is offered for what the host has: its text under every name an app may
/// look for.
pub fn for_apps(offered: &[String]) -> Vec<String> {
    let mut formats: Vec<String> = Vec::with_capacity(offered.len() + TEXT_NAMES.len());
    for name in offered {
        if TEXT_NAMES.contains(&name.as_str()) {
            for text in [TEXT, "text/plain", "UTF8_STRING", "STRING", "TEXT"] {
                if !formats.iter().any(|format| format == text) {
                    formats.push(text.to_owned());
                }
            }
        } else if !formats.contains(name) {
            formats.push(name.clone());
        }
    }
    formats
}

/// The name in `offered` of the content the reader asks for as `wanted`.
pub fn source_name<'a>(offered: &'a [String], wanted: &str) -> Option<&'a str> {
    if let Some(same) = offered.iter().find(|name| *name == wanted) {
        return Some(same);
    }
    if !TEXT_NAMES.contains(&wanted) {
        return None;
    }
    [TEXT, "UTF8_STRING", "text/plain", "STRING", "TEXT"]
        .iter()
        .find_map(|text| offered.iter().find(|name| name == text))
        .map(String::as_str)
}

/// The paths of a `text/uri-list` that are files of this guest.
pub fn local_files(list: &str) -> Vec<String> {
    list.lines()
        .map(str::trim)
        .filter(|line| !line.starts_with('#'))
        .filter_map(|line| line.strip_prefix("file://"))
        .filter_map(|rest| rest.find('/').map(|at| &rest[at..]))
        .filter_map(decode)
        .collect()
}

/// `path` as an address in a `text/uri-list`.
pub fn address(path: &str) -> String {
    use std::fmt::Write as _;
    let mut out = String::from("file://");
    for byte in path.bytes() {
        if byte.is_ascii_alphanumeric() || b"/-_.~".contains(&byte) {
            out.push(char::from(byte));
        } else {
            let _ = write!(out, "%{byte:02X}");
        }
    }
    out
}

fn decode(path: &str) -> Option<String> {
    let bytes = path.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        if bytes[at] == b'%' {
            let hex = path.get(at + 1..at + 3)?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            at += 3;
        } else {
            out.push(bytes[at]);
            at += 1;
        }
    }
    String::from_utf8(out)
        .ok()
        .filter(|path| !path.contains('\0'))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(list: &[&str]) -> Vec<String> {
        list.iter().map(|name| (*name).to_owned()).collect()
    }

    #[test]
    fn lfr5_an_x11_apps_text_is_text_for_the_host() {
        let offered = names(&["TIMESTAMP", "TARGETS", "UTF8_STRING", "text/html", "STRING"]);
        assert_eq!(for_host(&offered), [TEXT, "text/html"]);
        assert_eq!(source_name(&offered, TEXT), Some("UTF8_STRING"));
        assert_eq!(source_name(&offered, "text/html"), Some("text/html"));
        assert_eq!(source_name(&offered, "image/png"), None);
    }

    #[test]
    fn lfr5_the_hosts_text_has_every_name_an_app_looks_for() {
        let offered = for_apps(&names(&[TEXT, "text/html"]));
        for name in ["UTF8_STRING", "text/plain", TEXT, "text/html"] {
            assert!(offered.iter().any(|format| format == name), "{name}");
        }
    }

    #[test]
    fn lfr5_copied_files_are_read_from_their_addresses() {
        let list = "# from a file manager\r\nfile:///home/me/a%20b.txt\r\n\
                    file://desk/tmp/%ED%95%9C.png\r\nhttps://example.com/x\r\nfile:///bad%2\r\n";
        assert_eq!(local_files(list), ["/home/me/a b.txt", "/tmp/한.png"]);
        assert_eq!(address("/tmp/한 b.png"), "file:///tmp/%ED%95%9C%20b.png");
        assert_eq!(local_files(&address("/tmp/한 b.png")), ["/tmp/한 b.png"]);
    }
}
