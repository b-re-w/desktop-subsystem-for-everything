//! The actions a package brings itself: programs, functions of libraries, and scripts.
//!
//! A function of a library is called in a program of its own ([`crate::call`]): the library may be
//! for other programs than this one, and may break. It gets a product of its own, which knows what
//! this one knows, and what it changes there is changed here afterwards.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::ptr::null;

use dsx_base::user::OwnedHandle;
use windows_sys::Win32::System::Threading::{
    CreateProcessW, GetExitCodeProcess, WaitForSingleObject, INFINITE, PROCESS_INFORMATION,
    STARTUPINFOW,
};

use crate::call::State;
use crate::install::{Installation, Next};
use crate::msi::{said, wide, Result};
use crate::script;

/// What a library's function ends with when nothing more is to do (`ERROR_NO_MORE_ITEMS`).
const ENOUGH: u32 = 259;

struct Own {
    name: String,
    kind: i32,
    source: String,
    target: String,
}

impl Own {
    /// What it is, without how it is done.
    fn what(&self) -> i32 {
        self.kind & 0x3F
    }

    /// It is done with what changes the computer, and is told only what was written down for it.
    fn is_told(&self) -> bool {
        self.kind & 0x400 != 0
    }

    /// It takes back what was done when the installation fails.
    fn takes_back(&self) -> bool {
        self.is_told() && self.kind & 0x100 != 0
    }

    fn is_at_the_end(&self) -> bool {
        self.is_told() && self.kind & 0x200 != 0
    }

    /// The installation goes on however it ends.
    fn may_fail(&self) -> bool {
        self.kind & 0x40 != 0
    }

    /// Nobody waits for it.
    fn goes_on(&self) -> bool {
        self.kind & 0xC0 == 0xC0
    }
}

impl Installation {
    fn own(&self, action: &str) -> Result<Own> {
        let unknown = || format!("the package has an action {action}, which is not known here");
        if !self.database.has("CustomAction")? {
            return Err(unknown());
        }
        let query = "SELECT `Type`,`Source`,`Target` FROM `CustomAction` WHERE `Action`=?";
        let rows = self.database.select(query, &[action])?;
        let row = rows.first().ok_or_else(unknown)?;
        Ok(Own {
            name: action.to_owned(),
            kind: row.number(1).unwrap_or(0),
            source: row.text(2),
            target: row.text(3),
        })
    }

    pub fn do_own(&self, action: &str) -> Result<Next> {
        let own = self.own(action)?;
        let told = if own.is_told() {
            self.session.property(action)
        } else {
            String::new()
        };
        self.do_or_keep(&own, &told)
    }

    fn do_or_keep(&self, own: &Own, told: &str) -> Result<Next> {
        if own.takes_back() {
            return Ok(Next::GoOn);
        }
        if own.is_at_the_end() {
            let mut kept = self.at_the_end.borrow_mut();
            kept.push((own.name.clone(), told.to_owned()));
            return Ok(Next::GoOn);
        }
        self.start(own, told)
    }

    /// Does what was kept for the end.
    pub fn finish(&self, action: &str, told: &str) -> Result<()> {
        self.start(&self.own(action)?, told).map(drop)
    }

    fn start(&self, own: &Own, told: &str) -> Result<Next> {
        let done = match own.what() {
            // Setting a folder and a property.
            35 | 51 => self.session.act(&own.name).map(|()| 0),
            // Ending the installation, with why.
            19 => return Err(self.session.format(&own.target)?),
            1 => self.call(own, &self.unpack("Binary", &own.source, ".dll")?, told),
            17 => self.call(own, &self.file_of(own)?, told),
            2 => self.run_program(own, &self.unpack("Binary", &own.source, ".exe")?),
            18 => self.run_program(own, &self.file_of(own)?),
            50 => self.run_program(own, Path::new(&self.session.property(&own.source))),
            34 => {
                let line = self.session.format(&own.target)?;
                let folder = self.session.target(&own.source)?;
                run(&line, Some(&folder), !own.goes_on())
            }
            // JScript is the odd one of each pair, VBScript the even one.
            what @ (5 | 6 | 21 | 22 | 37 | 38 | 53 | 54) => self.run_script(own, what, told),
            _ => Err(format!(
                "the package installs another package by {}, which cannot be done here",
                own.name
            )),
        };
        match done {
            Ok(0) => Ok(Next::GoOn),
            Ok(ENOUGH) => Ok(Next::Enough),
            _ if own.may_fail() => Ok(Next::GoOn),
            Ok(code) => Err(format!(
                "the package's action {} ended with {code}: {}",
                own.name,
                said(code)
            )),
            Err(why) => Err(why),
        }
    }

    fn file_of(&self, own: &Own) -> Result<PathBuf> {
        let path = self.installed_file(&own.source)?;
        path.map(PathBuf::from)
            .ok_or_else(|| format!("{} is not installed, which {} is", own.source, own.name))
    }

    fn run_program(&self, own: &Own, program: &Path) -> Result<u32> {
        let arguments = self.session.format(&own.target)?;
        let line = format!("\"{}\" {arguments}", program.display());
        run(&line, None, !own.goes_on())
    }

    /// Calls the function the action names, and does what it asked for.
    fn call(&self, own: &Own, library: &Path, told: &str) -> Result<u32> {
        let state = State {
            costed: self.costed.get(),
            properties: self.known(told)?,
            asked: Vec::new(),
        };
        let file = self.temporary.path(".json");
        state.write(&file)?;
        let program = beside(caller_for(machine_of(library)?)?)?;
        let line = format!(
            "\"{}\" call \"{}\" \"{}\" \"{}\" \"{}\"",
            program.display(),
            self.package,
            library.display(),
            own.target,
            file.display()
        );
        let code = run(&line, None, true)?;
        let after = State::read(&file)?;
        self.learn(state.properties, after.properties);
        for (action, told) in after.asked {
            let asked = self.own(&action)?;
            self.do_or_keep(&asked, &told)?;
        }
        Ok(code)
    }

    fn run_script(&self, own: &Own, what: i32, told: &str) -> Result<u32> {
        let ending = if what % 2 == 1 { ".js" } else { ".vbs" };
        let text = |text: &str| {
            let path = self.temporary.path(ending);
            script::write(&path, text).map(|()| path)
        };
        let (file, function) = match what {
            5 | 6 => (
                self.unpack("Binary", &own.source, ending)?,
                own.target.as_str(),
            ),
            21 | 22 => (self.file_of(own)?, own.target.as_str()),
            53 | 54 => (
                text(&self.session.property(&own.source))?,
                own.target.as_str(),
            ),
            _ => (text(&own.target)?, ""),
        };
        let before = self.known(told)?;
        let answer = self.temporary.path(".txt");
        let run_by = self.temporary.path(".wsf");
        let product = script::Product {
            package: &self.package,
            costed: self.costed.get(),
            level: &self.session.property("INSTALLLEVEL"),
            chosen: &self.session.chosen()?,
            properties: &before,
        };
        script::write(&run_by, &script::whole(&product, &file, function, &answer))?;
        let system = self.session.property("WindowsFolder");
        let line = format!(
            r#""{system}System32\cscript.exe" //nologo "{}""#,
            run_by.display()
        );
        run(&line, None, true)?;
        // One that broke did not come to its last line.
        let (code, after) = script::read(&answer)
            .ok_or_else(|| format!("the package's script {} broke", own.name))?;
        self.learn(before, after);
        Ok(code)
    }

    /// What an action knows of the product.
    fn known(&self, told: &str) -> Result<Vec<(String, String)>> {
        let mut properties = self.session.properties()?;
        properties.retain(|(name, _)| name != TOLD);
        if !told.is_empty() {
            properties.push((TOLD.into(), told.into()));
        }
        Ok(properties)
    }

    /// Takes over what an action changed.
    fn learn(&self, before: Vec<(String, String)>, after: Vec<(String, String)>) {
        for (name, value) in changes(&before, &after) {
            if name != TOLD {
                self.session.set(name, value);
            }
        }
    }
}

/// The property in which an action finds what was written down for it.
const TOLD: &str = "CustomActionData";

type Properties = [(String, String)];

/// The properties of `after` that `before` has not or has otherwise, and those that went, empty.
fn changes<'a>(before: &'a Properties, after: &'a Properties) -> Vec<(&'a str, &'a str)> {
    let has = |all: &Properties, name: &str| all.iter().any(|(known, _)| known == name);
    let new = (after.iter())
        .filter(|one| !before.contains(one))
        .map(|(name, value)| (name.as_str(), value.as_str()));
    let gone = (before.iter())
        .filter(|(name, _)| !has(after, name))
        .map(|(name, _)| (name.as_str(), ""));
    new.chain(gone).collect()
}

/// Runs the command `line`, and gives what the program ended with; 0 when nobody waits for it.
fn run(line: &str, folder: Option<&str>, waits: bool) -> Result<u32> {
    let mut letters = wide(line);
    let folder = folder.map(wide);
    let start = STARTUPINFOW {
        cb: size_of::<STARTUPINFOW>() as u32,
        ..STARTUPINFOW::default()
    };
    let mut made = PROCESS_INFORMATION::default();
    // SAFETY: every text ends with a zero, and the handles are closed once.
    unsafe {
        let started = CreateProcessW(
            null(),
            letters.as_mut_ptr(),
            null(),
            null(),
            1,
            0,
            null(),
            folder.as_ref().map_or(null(), |folder| folder.as_ptr()),
            &start,
            &mut made,
        );
        if started == 0 {
            let why = std::io::Error::last_os_error();
            return Err(format!("starting {line}: {why}"));
        }
        let (process, _thread) = (OwnedHandle(made.hProcess), OwnedHandle(made.hThread));
        let mut code = 0;
        if waits {
            WaitForSingleObject(process.0, INFINITE);
            GetExitCodeProcess(process.0, &mut code);
        }
        Ok(code)
    }
}

/// The processors a program can be for, as its file numbers them.
const X86: u16 = 0x014C;
const X64: u16 = 0x8664;
const ARM64: u16 = 0xAA64;

/// The processor the program or library `path` is for.
fn machine_of(path: &Path) -> Result<u16> {
    let read = || -> std::io::Result<u16> {
        let mut file = File::open(path)?;
        let mut place = [0; 4];
        file.seek(SeekFrom::Start(0x3C))?;
        file.read_exact(&mut place)?;
        // The number comes after four letters.
        file.seek(SeekFrom::Start(u64::from(u32::from_le_bytes(place)) + 4))?;
        let mut machine = [0; 2];
        file.read_exact(&mut machine)?;
        Ok(u16::from_le_bytes(machine))
    };
    read().map_err(|why| format!("reading {}: {why}", path.display()))
}

pub fn is_narrow(path: &Path) -> bool {
    machine_of(path).is_ok_and(|machine| machine == X86)
}

/// The one of this program's kind that can call a library for `machine`. They lie beside each other,
/// with names that end as those of the libraries the sandbox gives its programs.
fn caller_for(machine: u16) -> Result<&'static str> {
    let own = if cfg!(target_arch = "aarch64") {
        ARM64
    } else {
        X64
    };
    match machine {
        X86 => Ok("dsw-package32.exe"),
        machine if machine == own => Ok("dsw-package.exe"),
        X64 => Ok("dsw-packagex64.exe"),
        _ => Err("the package has a library for another processor".into()),
    }
}

fn beside(name: &str) -> Result<PathBuf> {
    let own = std::env::current_exe().map_err(|why| format!("finding this program: {why}"))?;
    Ok(own.with_file_name(name))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn own(kind: i32) -> Own {
        Own {
            name: String::new(),
            kind,
            source: String::new(),
            target: String::new(),
        }
    }

    #[test]
    fn w_fr11_an_action_of_a_package_says_when_it_is_done() {
        // At once, whatever it ends with.
        let now = own(1 | 0x40);
        assert!(now.what() == 1 && now.may_fail() && !now.is_told());
        assert!(own(2 | 0xC0).goes_on() && !own(2 | 0x80).goes_on());
        let told = own(1 | 0x400 | 0x800);
        assert!(told.is_told() && !told.takes_back() && !told.is_at_the_end());
        assert!(own(1 | 0x400 | 0x100).takes_back());
        assert!(own(1 | 0x400 | 0x200).is_at_the_end());
        // Without the first of the two this says how often it is done.
        assert!(!own(1 | 0x100).takes_back());
    }

    #[test]
    fn w_fr11_what_an_action_changed_is_known_afterwards() {
        let known = |all: &[(&str, &str)]| -> Vec<(String, String)> {
            all.iter()
                .map(|(name, value)| (name.to_string(), value.to_string()))
                .collect()
        };
        let before = known(&[("A", "1"), ("B", "2"), ("C", "3")]);
        let after = known(&[("A", "1"), ("B", "4"), ("D", "5")]);
        assert_eq!(
            changes(&before, &after),
            [("B", "4"), ("D", "5"), ("C", "")]
        );
    }

    #[test]
    fn w_fr11_a_library_is_called_by_a_program_of_its_kind() {
        let own = machine_of(&std::env::current_exe().unwrap()).unwrap();
        assert!(caller_for(own).is_ok());
        assert_eq!(caller_for(X86), Ok("dsw-package32.exe"));
        let system = std::env::var("SystemRoot").unwrap();
        assert!(is_narrow(&Path::new(&system).join(r"SysWOW64\cmd.exe")));
    }
}
