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
