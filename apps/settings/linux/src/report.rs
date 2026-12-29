//! What a subsystem's program says of its installed systems, and the words that change them.

use serde::Deserialize;

use crate::texts::Texts;

/// One line of `settings --json`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct Report {
    /// Of the subsystem.
    pub version: String,
    /// The subsystem runs, and did not answer its own program.
    pub unreachable: bool,
    pub instances: Vec<Instance>,
}

impl Report {
    pub fn parse(line: &str) -> Option<Report> {
        serde_json::from_str(line).ok()
    }
}

/// One installed system.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Instance {
    pub id: String,
    pub name: String,
    pub sandbox: bool,
    /// Whether this one opens when none is named.
    pub default: bool,
    pub state: String,
    pub problem: String,
    pub options: Vec<Setting>,
    pub shares: Vec<Share>,
    pub folders: Vec<String>,
    pub ports: Vec<Port>,
    /// None for a system that was installed whole.
    #[serde(default)]
    pub features: Option<Features>,
    /// Those it has, and those it can have.
    #[serde(default)]
    pub desktops: Vec<Desktop>,
}

/// A desktop of a system, whose kernel it shares. One that keeps the system's programs is a part of it, and
/// any other has files and a state of its own.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Desktop {
    pub id: String,
    pub name: String,
    pub recommended: bool,
    pub added: bool,
    pub keeps_programs: bool,
    /// Empty for one that is a part of its system or is not added.
    pub state: String,
    pub problem: String,
}

impl Desktop {
    /// How it is, and whether the programs that are installed in the system are in it: that is known
    /// before it is added.
    pub fn text(&self, texts: &Texts) -> String {
        let mut lines = Vec::new();
        if self.added && self.state.is_empty() {
            lines.push(texts.get("Desktop_Added"));
        } else if self.added {
            lines.push(texts.get(&format!("State_{}", self.state)));
        } else if self.recommended {
            lines.push(texts.get("Desktop_Recommended"));
        }
        if !self.problem.is_empty() {
            lines.push(self.problem.clone());
        }
        lines.push(texts.get(match self.keeps_programs {
            true => "Desktop_Same",
            false => "Desktop_Apart",
        }));
        lines.join("\n")
    }

    /// Whether its files are deleted with it, which the user is told before.
    pub fn deletes_files(&self) -> bool {
        self.added && !self.keeps_programs
    }
}

/// What a system comes with, piece by piece: its features, and how they go.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Features {
    /// How many bytes it takes to start, and how many are of no feature.
    pub always: u64,
    pub shared: u64,
    pub options: Vec<Setting>,
    #[serde(rename = "features")]
    pub all: Vec<Feature>,
    pub offline: Offline,
}

/// Whether everything is to be on this computer, for use without the internet, and how many of its bytes are.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Offline {
    pub on: bool,
    pub here: u64,
    pub whole: u64,
}

impl Offline {
    /// What turning it on brings, how far that is, or that it is done. `size` writes a number of bytes.
    pub fn text(&self, texts: &Texts, size: impl Fn(u64) -> String) -> String {
        let whole = size(self.whole);
        match self.on {
            false => {
                let left = size(self.whole.saturating_sub(self.here));
                texts.fill("Offline_Off", &[&left])
            }
            true if self.here < self.whole => {
                texts.fill("Offline_Coming", &[&size(self.here), &whole])
            }
            true => texts.fill("Offline_All", &[&whole]),
        }
    }
}

/// A feature of a system: a package it comes with. The sizes are in bytes.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Feature {
    pub name: String,
    /// `none`, `as used`, `all` or `always`.
    pub state: String,
    /// The user chose it, so it does not go by itself.
    pub chosen: bool,
    pub size: u64,
    /// How much comes back when it is removed, and how much comes when it is added.
    pub frees: u64,
    pub comes: u64,
    /// As `2026-12-27`.
    pub last_used: Option<String>,
}

/// A setting of a system: a switch, which is `on` or `off`, or a text.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Setting {
    pub name: String,
    pub switch: bool,
    pub value: String,
}

/// The host's drives or one of its standard folders, and whether the system sees it.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Share {
    pub name: String,
    pub on: bool,
}

/// A port of a system, and where the host's programs reach it.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Port {
    pub port: u16,
    /// Whether it is of UDP; of TCP otherwise, and where nothing is said of it.
    #[serde(default)]
    pub udp: bool,
    pub program: String,
    pub listening: bool,
    pub open: bool,
    pub host_port: u16,
    pub taken: bool,
    pub changeable: bool,
}

impl Instance {
    /// How it is, and that it is a sandbox when it is one.
    pub fn state_text(&self, texts: &Texts) -> String {
        let state = texts.get(&format!("State_{}", self.state));
        if self.sandbox {
            texts.fill("Item_Name", &[&texts.get("Sandbox"), &state])
        } else {
            state
        }
    }

    /// The words that make this system the one that opens when none is named.
    pub fn make_default(&self) -> Vec<String> {
        words(&["set-default", &self.id])
    }

    /// The words that open a terminal window, which asks for the default user.
    pub fn set_up_user(&self) -> Vec<String> {
        words(&["set-up-user", &self.id])
    }

    /// The words that turn a setting on or off.
    pub fn turn(&self, setting: &str, on: bool) -> Vec<String> {
        words(&["option", &self.id, setting, on_or_off(on)])
    }

    /// The words that give a setting the text that was typed; `None` when it has that already. An
    /// empty one is what it is without a choice, except for a command, which there is then none of.
    pub fn set(&self, setting: &Setting, typed: &str) -> Option<Vec<String>> {
        let typed = typed.trim();
        let value = if typed.is_empty() && setting.name != "boot-command" {
            "--reset"
        } else {
            typed
        };
        (typed != setting.value).then(|| words(&["option", &self.id, &setting.name, value]))
    }

    /// The words that add a feature, or remove it.
    pub fn feature(&self, name: &str, adds: bool) -> Vec<String> {
        words(&[
            "features",
            &self.id,
            if adds { "add" } else { "remove" },
            name,
        ])
    }

    /// The words that add a desktop, or remove it.
    pub fn desktop(&self, id: &str, adds: bool) -> Vec<String> {
        words(&["desktop", &self.id, if adds { "add" } else { "remove" }, id])
    }

    /// The words that remove every feature that came by itself.
    pub fn remove_unchosen(&self) -> Vec<String> {
        words(&["features", &self.id, "remove", "--unchosen"])
    }

    /// The words that share a folder of the host's, by its name or its path, or end that.
    pub fn share(&self, what: &str, on: bool) -> Vec<String> {
        words(&["share", &self.id, what, on_or_off(on)])
    }

    /// The words that open or close a port. The host's port stays the one chosen.
    pub fn open(&self, port: &Port, on: bool) -> Vec<String> {
        words(&["port", &self.id, &port.word(), on_or_off(on)])
    }

    /// The words that give a port the number that was typed on the host; `None` when it has that
    /// already, and an error for what is no port.
    pub fn move_port(
        &self,
        port: &Port,
        typed: &str,
        texts: &Texts,
    ) -> Result<Option<Vec<String>>, String> {
        let typed = typed.trim();
        let digits = !typed.is_empty() && typed.bytes().all(|byte| byte.is_ascii_digit());
        let number = typed.parse::<u16>().ok();
        match number.filter(|number| digits && *number != 0) {
            None => Err(texts.get("Port_Invalid")),
            Some(number) if number == port.host_port => Ok(None),
            Some(number) => Ok(Some(words(&[
                "port",
                &self.id,
                &port.word(),
                on_or_off(port.open),
                &number.to_string(),
            ]))),
        }
    }
}

impl Features {
    /// Those that are on this computer, or every one that `search` finds.
    pub fn found(&self, search: &str) -> Vec<&Feature> {
        let search = search.trim().to_lowercase();
        let is_found = |one: &&Feature| match search.is_empty() {
            true => one.size > 0,
            false => one.name.to_lowercase().contains(&search),
        };
        self.all.iter().filter(is_found).collect()
    }

    /// Whether any came by itself.
    pub fn has_unchosen(&self) -> bool {
        !self.offline.on && self.all.iter().any(|one| one.size > 0 && !one.chosen)
    }
}

impl Feature {
    /// How it is, whose choice that was, and when it was used last, a day that `date` writes.
    pub fn text(&self, texts: &Texts, date: impl Fn(&str) -> String) -> String {
        let mut text = texts.get(&format!("Feature_{}", self.state));
        if self.chosen && self.state != "always" {
            text = texts.fill("Item_Name", &[&text, &texts.get("Feature_Chosen")]);
        }
        if let Some(day) = &self.last_used {
            let last = texts.fill("Feature_Last", &[&date(day)]);
            text = texts.fill("Item_Name", &[&text, &last]);
        }
        text
    }

    pub fn offers_add(&self) -> bool {
        matches!(self.state.as_str(), "none" | "as used")
    }

    pub fn offers_remove(&self) -> bool {
        matches!(self.state.as_str(), "as used" | "all")
    }
}

impl Setting {
    pub fn title(&self, texts: &Texts) -> String {
        texts.get(&format!("Option_{}", self.name))
    }

    /// Whether this is the default user, and nobody is yet.
    pub fn needs_user(&self) -> bool {
        self.name == "default-user" && self.value.is_empty()
    }
}

impl Port {
    pub fn title(&self, texts: &Texts) -> String {
        let protocol = if self.udp { "UDP" } else { "TCP" };
        texts.fill("Port_Name", &[&format!("{} ({protocol})", self.port)])
    }

    /// The word a subsystem's program knows it by.
    fn word(&self) -> String {
        format!("{}{}", self.port, if self.udp { "/udp" } else { "" })
    }

    /// What tells it from the others of its system.
    pub fn id(&self) -> (u16, bool) {
        (self.port, self.udp)
    }

    /// Who listens, and that another program of the host has the port.
    pub fn text(&self, texts: &Texts) -> String {
        let who = if self.listening {
            texts.fill("Port_Listening", &[&self.program])
        } else {
            texts.get("Port_Idle")
        };
        if !self.taken {
            return who;
        }
        let taken = texts.fill("Port_Taken", &[&self.host_port.to_string()]);
        format!("{who}\n{taken}")
    }
}

fn on_or_off(on: bool) -> &'static str {
    if on {
        "on"
    } else {
        "off"
    }
}

fn words(words: &[&str]) -> Vec<String> {
    words.iter().map(|word| (*word).to_owned()).collect()
}
