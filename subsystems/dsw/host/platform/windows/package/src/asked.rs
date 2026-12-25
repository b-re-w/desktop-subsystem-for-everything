//! What a package is installed with, and the words of the system's own command for it, `msiexec`:
//! an installer that hands its package to that is given this program instead.

use crate::msi::Result;

/// A package, and the properties it is given.
#[derive(Debug, PartialEq, Eq)]
pub struct Asked {
    pub package: String,
    pub properties: Vec<(String, String)>,
}

/// What a command for the system's installer comes to here.
#[derive(Debug, PartialEq, Eq)]
pub enum Command {
    Install(Asked),
    /// To repair or remove what the installer never heard of, since it installed nothing here.
    Unknown,
}

/// Reads `NAME=VALUE`. A package's own properties that others may give have capital letters.
fn property(word: &str) -> Option<(String, String)> {
    let (name, value) = word.split_once('=')?;
    let is_name = !name.is_empty()
        && name
            .chars()
            .all(|letter| letter.is_ascii_alphanumeric() || "_.".contains(letter));
    is_name.then(|| (name.to_ascii_uppercase(), value.to_owned()))
}

impl Asked {
    pub fn read(package: &str, words: &[&str]) -> Result<Asked> {
        let properties = words
            .iter()
            .map(|word| property(word).ok_or_else(|| format!("{word} is no property")))
            .collect::<Result<_>>()?;
        Ok(Asked {
            package: package.to_owned(),
            properties,
        })
    }
}

impl Command {
    /// Reads the words after `msiexec`. How much it shows and what it writes down of its work is
    /// left out: nothing is shown here.
    pub fn read(words: &[&str]) -> Result<Command> {
        let mut package = None;
        let mut properties = Vec::new();
        let mut words = words.iter();
        while let Some(word) = words.next() {
            let Some(option) = word.strip_prefix(['/', '-']) else {
                let property = property(word).ok_or_else(|| format!("{word} is no property"))?;
                properties.push(property);
                continue;
            };
            let mut next = || {
                let next = words.next().map(|word| word.to_string());
                next.ok_or_else(|| format!("{word} says nothing of what"))
            };
            match option.to_ascii_lowercase().as_str() {
                "i" | "package" => package = Some(next()?),
                "quiet" | "passive" | "norestart" | "promptrestart" | "forcerestart" => {}
                "x" | "uninstall" => return Ok(Command::Unknown),
                "t" => properties.push(("TRANSFORMS".into(), next()?)),
                option if option.starts_with('f') => return Ok(Command::Unknown),
                option if option.starts_with('q') => {}
                // How it logs, and to which file.
                option if option.starts_with('l') => drop(next()?),
                // The package without a space before it.
                option if option.starts_with('i') => package = Some(word[2..].to_owned()),
                option if option.starts_with('x') => return Ok(Command::Unknown),
                _ => return Err(format!("{word} cannot be done in the sandbox")),
            }
        }
        let package = package.ok_or("no package to install")?;
        Ok(Command::Install(Asked {
            package,
            properties,
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn w_fr11_a_command_for_the_systems_installer_is_understood() {
        let words = [
            "/i",
            r"C:\Temp\App.msi",
            "/qn",
            "/norestart",
            "/L*v",
            r"C:\Temp\log.txt",
            r"InstallDir=C:\My App",
            "REBOOT=ReallySuppress",
            "EMPTY=",
        ];
        let known = |name: &str, value: &str| (name.to_owned(), value.to_owned());
        let expected = Asked {
            package: r"C:\Temp\App.msi".into(),
            properties: vec![
                known("INSTALLDIR", r"C:\My App"),
                known("REBOOT", "ReallySuppress"),
                known("EMPTY", ""),
            ],
        };
        assert_eq!(Command::read(&words), Ok(Command::Install(expected)));
        let joined = Command::read(&[r"-iC:\App.msi"]);
        assert_eq!(
            joined,
            Asked::read(r"C:\App.msi", &[]).map(Command::Install)
        );
    }

    #[test]
    fn w_fr11_what_the_systems_installer_never_installed_is_unknown_to_it() {
        for words in [
            ["/x", "{2F0C8A35-3B5C-4C53-9A0E-6B1D6B0F1A11}"],
            ["/fa", r"C:\App.msi"],
        ] {
            assert_eq!(Command::read(&words), Ok(Command::Unknown));
        }
        assert!(Command::read(&["/a", r"C:\App.msi"]).is_err());
        assert!(Command::read(&["/i"]).is_err());
        assert!(Command::read(&[]).is_err());
    }
}
