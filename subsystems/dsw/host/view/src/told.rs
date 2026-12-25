//! What a program inside is told at its start: where its files and keys are, and what the user
//! opened to it. The host's program puts it into the new process, and each process into those it
//! starts, of 32 bits or 64, so it is text and not a structure of either.

/// What every program of one app is told.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Told {
    /// The folder the host keeps for the app's container. The kernel lets the app in there.
    pub profile: String,
    /// The app's drives, a folder in the profile with one folder for each letter.
    pub files: String,
    /// The app's keys, by the kernel's name for them.
    pub keys: String,
    /// The key what was refused is written to, by the kernel's name. The host's program hears of it.
    pub notes: String,
    /// The user, as the registry names their keys (`S-1-5-...`).
    pub user: String,
    /// The folder of the host's system.
    pub system: String,
    /// The folder of the sandbox's own programs.
    pub programs: String,
    /// The library each program inside is given, for 64 bits.
    pub library: String,
    /// The pipe the host's program opens offered files at; empty when no folder is offered.
    pub pipe: String,
    /// The folder of this run for copies of programs that are in offered folders
    /// ([`crate::copies`]); empty when no folder is offered.
    pub copies: String,
    /// What the host's taskbar knows the app by, and what the program that was started and its
    /// windows ([`crate::shown`]).
    pub app: String,
    pub window_id: String,
    /// The folders the user opened to the app, and whether it may write there.
    pub folders: Vec<(String, bool)>,
    /// Those of them that have another path inside, of short names (`E:\PHOTOS~1`), before it: the
    /// host gives each folder on the app's own drives such a name, those above an offered one too,
    /// and older programs ask for a path of these names and go on with that.
    pub short_names: Vec<(String, String)>,
    /// Each drive's letter, and the kernel's name for its device.
    pub drives: Vec<(char, String)>,
    /// Whether the app is being installed: its installer is told that it is an administrator,
    /// since everything it does with that right happens in the app's own files and keys.
    pub installing: bool,
}

impl Told {
    /// As it is put into a process.
    pub fn text(&self) -> String {
        let mut text = String::new();
        let mut line = |name: &str, value: &str| {
            text.push_str(name);
            text.push('=');
            text.push_str(value);
            text.push('\n');
        };
        line("profile", &self.profile);
        line("files", &self.files);
        line("keys", &self.keys);
        line("notes", &self.notes);
        line("user", &self.user);
        line("system", &self.system);
        line("programs", &self.programs);
        line("library", &self.library);
        line("pipe", &self.pipe);
        line("copies", &self.copies);
        line("app", &self.app);
        line("window", &self.window_id);
        for (folder, writes) in &self.folders {
            line(if *writes { "writes" } else { "reads" }, folder);
        }
        for (short, folder) in &self.short_names {
            // No name of a file has this letter.
            line("short", &format!("{short}|{folder}"));
        }
        for (drive, device) in &self.drives {
            line("drive", &format!("{drive}{device}"));
        }
        if self.installing {
            line("installing", "");
        }
        text
    }

    /// What `text` says, or `None` when something every program needs is missing in it.
    pub fn read(text: &str) -> Option<Told> {
        let mut told = Told::default();
        for line in text.lines() {
            let (name, value) = line.split_once('=')?;
            let value = value.to_owned();
            match name {
                "profile" => told.profile = value,
                "files" => told.files = value,
                "keys" => told.keys = value,
                "notes" => told.notes = value,
                "user" => told.user = value,
                "system" => told.system = value,
                "programs" => told.programs = value,
                "library" => told.library = value,
                "pipe" => told.pipe = value,
                "copies" => told.copies = value,
                "app" => told.app = value,
                "window" => told.window_id = value,
                "writes" => told.folders.push((value, true)),
                "reads" => told.folders.push((value, false)),
                "short" => {
                    let (short, folder) = value.split_once('|')?;
                    told.short_names.push((short.to_owned(), folder.to_owned()));
                }
                "drive" => {
                    let mut letters = value.chars();
                    told.drives
                        .push((letters.next()?, letters.as_str().to_owned()));
                }
                "installing" => told.installing = true,
                _ => return None,
            }
        }
        let needed = [
            &told.profile,
            &told.files,
            &told.keys,
            &told.notes,
            &told.user,
            &told.system,
            &told.programs,
            &told.library,
            &told.app,
            &told.window_id,
        ];
        needed.iter().all(|value| !value.is_empty()).then_some(told)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) fn told() -> Told {
        Told {
            profile: r"C:\Users\me\AppData\Local\Packages\dsw.app\AC".into(),
            files: r"C:\Users\me\AppData\Local\Packages\dsw.app\AC\S".into(),
            keys: r"\REGISTRY\USER\S-1-5-21-1\Software\DSW\app".into(),
            notes: r"\REGISTRY\USER\S-1-5-21-1\Software\DSW\app\Notes\1".into(),
            user: "S-1-5-21-1".into(),
            system: r"C:\Windows".into(),
            programs: r"C:\Program Files\DSW".into(),
            library: r"C:\Program Files\DSW\dsw-inside64.dll".into(),
            pipe: r"\\.\pipe\dsw.1".into(),
            copies: r"C:\Users\me\AppData\Local\Packages\dsw.app\AC\R\1-0".into(),
            app: "DSW.app".into(),
            window_id: "DSW.app.Notepad".into(),
            folders: vec![
                (r"E:\Photos".into(), false),
                (r"E:\Work".into(), true),
                (r"E:\My Photos of 2026".into(), false),
            ],
            short_names: vec![(r"E:\MYPHOT~1".into(), r"E:\My Photos of 2026".into())],
            drives: vec![
                ('C', r"\Device\HarddiskVolume3".into()),
                ('E', r"\Device\HarddiskVolume5".into()),
            ],
            installing: true,
        }
    }

    #[test]
    fn w_fr11_a_program_reads_what_it_was_told() {
        assert_eq!(Told::read(&told().text()), Some(told()));
        assert_eq!(Told::read("profile=C:\\a\n"), None);
        assert_eq!(Told::read("no such line"), None);
    }
}
