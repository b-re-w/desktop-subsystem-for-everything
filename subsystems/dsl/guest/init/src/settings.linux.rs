//! What a distribution's own settings are as it starts: what its `/etc/wsl.conf` says, and the
//! files and units by which the settings hold in it.
//!
//! The file is the guest's. Nothing it says keeps a distribution from starting: what DSL does not
//! have, or cannot take, is named in the log and left out.

use std::os::unix::fs::FileTypeExt;

use dsl_base_protocol::settings::{self as rules, host_name_of, FILE, MOST};
use dsl_base_protocol::types::Settings;
use dsl_integration::root::Root;
use dsl_integration::tree::Tree;

use crate::services::Layers;
use crate::units::{Addition, Entry, Scope};

/// The most lines of the log that one file has.
const LINES: usize = 20;

/// The file by which DSL's programs in a distribution know which one it is.
const ID: &str = "/run/dsl/id";

/// The command that runs once the distribution is up.
const BOOT: &str = "/run/dsl/boot";

const BOOT_PATH: &str = "\
[Unit]
Description=Waits until the distribution is up
[Path]
PathExists=/run/dsl/up
";

/// It stays active once its command ended, so the command runs once.
const BOOT_SERVICE: &str = "\
[Unit]
Description=The command the user has run at each start
[Service]
ExecStart=-/bin/sh /run/dsl/boot
RemainAfterExit=yes
";

/// The names of the distribution's DNS servers, which DSL writes.
const RESOLV: &str = "/run/systemd/resolve/";

/// What the distribution `id` says of its settings itself.
pub fn read(id: &str, layers: Layers) -> Settings {
    let (settings, wrong) = match text(layers) {
        Ok(None) => return Settings::default(),
        Ok(Some(text)) => rules::read(&text),
        Err(why) => (Settings::default(), vec![why]),
    };
    for line in wrong.iter().take(LINES) {
        eprintln!("dsl-init: {FILE} of {id}: {line}");
    }
    if wrong.len() > LINES {
        eprintln!("dsl-init: {FILE} of {id}: {} more", wrong.len() - LINES);
    }
    settings
}

/// The text of the file, the user's before the publisher's.
fn text(layers: Layers) -> Result<Option<String>, String> {
    let open = [layers.user, layers.image].map(Root::open);
    let layers: Vec<&Root> = open.iter().flatten().collect();
    for layer in &layers {
        let Ok(file) = layer.at(FILE, libc::O_PATH | libc::O_NOFOLLOW) else {
            continue;
        };
        let kind = file.metadata().map_err(|why| why.to_string())?.file_type();
        // How the overlay file system keeps that a file was deleted.
        if kind.is_char_device() {
            return Ok(None);
        }
        let read = if kind.is_symlink() {
            // It may lead to a file of the other's.
            layers.iter().find_map(|layer| layer.read(FILE, MOST))
        } else {
            layer.read(FILE, MOST)
        };
        let bytes = read.ok_or_else(|| format!("it is no file of at most {MOST} bytes"))?;
        return Ok(Some(String::from_utf8_lossy(&bytes).into_owned()));
    }
    Ok(None)
}

/// The word that has systemd take the name that was set, whatever `/etc/hostname` says.
pub fn host_name_word(settings: &Settings) -> Option<String> {
    let name = settings.host_name.as_ref()?;
    Some(format!("systemd.hostname={name}"))
}

/// What DSL adds to the distribution `id` for its settings. A file of the user's own at one of
/// these places in `/etc` is seen before it.
pub fn additions(id: &str, settings: &Settings) -> Vec<Addition> {
    let file = |path: &str, text: String| Addition::File {
        path: path.to_owned(),
        bytes: text.into_bytes(),
        mode: 0o644,
    };
    let name = host_name_of(id, settings);
    let mut additions = vec![
        file(ID, format!("{id}\n")),
        file("/etc/hostname", format!("{name}\n")),
    ];
    if settings.hosts_file != Some(false) {
        let text = format!(
            "# DSL makes this file at each start. One that you write in its place stays.\n\
             127.0.0.1\tlocalhost\n127.0.1.1\t{name}\n\
             ::1\tip6-localhost ip6-loopback localhost\nff02::1\tip6-allnodes\n\
             ff02::2\tip6-allrouters\n"
        );
        additions.push(file("/etc/hosts", text));
    }
    let command = settings.boot_command.as_deref().unwrap_or_default();
    if !command.is_empty() {
        additions.push(file(BOOT, format!("{command}\n")));
        additions.extend(
            [("path", BOOT_PATH, true), ("service", BOOT_SERVICE, false)].map(
                |(kind, text, started)| Addition::Unit {
                    scope: Scope::System,
                    name: format!("dsl-boot.{kind}"),
                    text: text.to_owned(),
                    started,
                },
            ),
        );
    }
    additions
}

/// Takes out of `entries` what the settings leave to the user.
pub fn leave_out(entries: &mut Vec<Entry>, settings: &Settings) {
    if settings.resolv_conf == Some(false) {
        entries
            .retain(|entry| !matches!(entry, Entry::File { path, .. } if path.starts_with(RESOLV)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units;
    use std::fs;
    use std::path::PathBuf;

    fn layers(name: &str) -> [PathBuf; 3] {
        let place = std::env::temp_dir().join(format!("dsl-own-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&place);
        let both = ["user", "image"].map(|layer| place.join(layer));
        for layer in &both {
            fs::create_dir_all(layer.join("etc")).unwrap();
        }
        let [user, image] = both;
        [place, user, image]
    }

    #[test]
    fn l_fr19_a_file_with_wrong_values_gives_the_others_and_is_never_in_the_way() {
        let [place, user, image] = layers("wrong");
        let read = || {
            read(
                "a",
                Layers {
                    user: &user,
                    image: &image,
                },
            )
        };
        assert_eq!(read(), Settings::default());
        fs::write(image.join("etc/wsl.conf"), "[user]\ndefault=image\n").unwrap();
        assert_eq!(read().default_user.as_deref(), Some("image"));
        let text = "[user]\ndefault=ana\n[network]\nhostname=a b\n[wsl2]\nmemory=4GB\n";
        fs::write(user.join("etc/wsl.conf"), text).unwrap();
        let settings = read();
        assert_eq!(settings.default_user.as_deref(), Some("ana"));
        assert_eq!(settings.host_name, None);
        fs::write(user.join("etc/wsl.conf"), vec![b'#'; MOST + 1]).unwrap();
        assert_eq!(read(), Settings::default());
        // Something else in its place, which nobody waits for.
        fs::remove_file(user.join("etc/wsl.conf")).unwrap();
        fs::create_dir(user.join("etc/wsl.conf")).unwrap();
        assert_eq!(read(), Settings::default());
        fs::remove_dir_all(place).unwrap();
    }

    fn entries(settings: &Settings) -> Vec<Entry> {
        let mut entries = units::entries(&[], &additions("a-1.2", settings));
        leave_out(&mut entries, settings);
        entries
    }

    fn has(entries: &[Entry], wanted: &str) -> bool {
        entries.iter().any(|entry| match entry {
            Entry::File { path, .. } | Entry::Overlaid { path, .. } => path == wanted,
            _ => false,
        })
    }

    #[test]
    fn l_fr19_the_files_the_user_keeps_themselves_are_not_made() {
        let both = ["/etc/hosts", "/run/systemd/resolve/stub-resolv.conf"];
        let made = entries(&Settings::default());
        assert!(both.iter().all(|path| has(&made, path)));
        let off = Settings {
            hosts_file: Some(false),
            resolv_conf: Some(false),
            ..Settings::default()
        };
        let made = entries(&off);
        assert!(!both.iter().any(|path| has(&made, path)));
        assert!(!has(&made, BOOT));
    }

    #[test]
    fn l_fr19_the_host_name_and_the_command_are_the_distributions() {
        let mut settings = Settings::default();
        assert_eq!(host_name_of("a-1.2", &settings), "a-1-2");
        assert_eq!(host_name_word(&settings), None);
        settings.host_name = Some("work".into());
        settings.boot_command = Some("echo $HOME > /tmp/it".into());
        assert_eq!(host_name_of("a-1.2", &settings), "work");
        let word = host_name_word(&settings);
        assert_eq!(word.as_deref(), Some("systemd.hostname=work"));
        let made = entries(&settings);
        let command = made.iter().find_map(|entry| match entry {
            Entry::File { path, text } if path == BOOT => Some(text.as_str()),
            _ => None,
        });
        assert_eq!(command, Some("echo $HOME > /tmp/it\n"));
        assert!(has(&made, "/run/systemd/system/dsl-boot.service"));
    }
}
