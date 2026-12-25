//! Kinds of files and of objects: which program opens them, and which library makes them.

use std::path::Path;
use std::process::Command;

use windows::core::HSTRING;
use windows::Win32::System::Ole::{LoadTypeLibEx, REGKIND_REGISTER};

use crate::custom::is_narrow;
use crate::install::Installation;
use crate::msi::Result;

impl Installation {
    pub fn register_classes(&self) -> Result<()> {
        let columns = "CLSID Context Component_ ProgId_Default Description AppId_ Icon_ IconIndex \
                       DefInprocHandler Argument FileTypeMask";
        for row in self.database.table("Class", columns)? {
            let Some(component) = self.component(&row.text(3)) else {
                continue;
            };
            let class = row.text(1);
            let path = format!(r"CLSID\{class}");
            let write = |below: &str, name: Option<&str>, text: &str| {
                self.write_class(component, &format!("{path}{below}"), name, text)
            };
            write("", None, &row.text(5))?;
            let mut server = self.key_path(component)?.unwrap_or_default();
            if row.text(2).starts_with("LocalServer") {
                server = format!("\"{server}\"");
            }
            let argument = self.session.format(&row.text(10))?;
            if !argument.is_empty() {
                server = format!("{server} {argument}");
            }
            write(&format!(r"\{}", row.text(2)), None, &server)?;
            let name = row.text(4);
            if !name.is_empty() {
                write(r"\ProgID", None, &name)?;
            }
            let app = row.text(6);
            if !app.is_empty() {
                write("", Some("AppID"), &app)?;
                self.register_app(&app, &row.text(3))?;
            }
            if let Some(icon) = self.icon(&row.text(7), row.number(8))? {
                write(r"\DefaultIcon", None, &icon)?;
            }
            let handler = match row.text(9).as_str() {
                "" => String::new(),
                "1" => "ole.dll".into(),
                "2" => "ole32.dll".into(),
                named => self.session.format(named)?,
            };
            if !handler.is_empty() {
                write(r"\InprocHandler32", None, &handler)?;
            }
            for (at, mask) in row.text(11).split(';').enumerate() {
                if !mask.is_empty() {
                    let kind = format!(r"FileType\{class}\{at}");
                    self.write_class(component, &kind, None, mask)?;
                }
            }
        }
        Ok(())
    }

    fn register_app(&self, app: &str, component: &str) -> Result<()> {
        let Some(component) = self.component(component) else {
            return Ok(());
        };
        let names = "RemoteServerName LocalService ServiceParameters DllSurrogate";
        for row in (self.database).table("AppId", &format!("AppId {names}"))? {
            if row.text(1) != app {
                continue;
            }
            let path = format!(r"AppID\{app}");
            self.write_class(component, &path, None, "")?;
            for (at, name) in names.split_whitespace().enumerate() {
                let text = self.session.format(&row.text(at as u32 + 2))?;
                if !text.is_empty() {
                    self.write_class(component, &path, Some(name), &text)?;
                }
            }
        }
        Ok(())
    }

    /// The names of kinds of files and objects. One belongs to what its class or an ending of files
    /// belongs to, and is written when that is installed.
    pub fn register_names(&self) -> Result<()> {
        let classes = self.database.table("Class", "CLSID Component_")?;
        let endings = self.database.table("Extension", "ProgId_ Component_")?;
        let columns = "ProgId ProgId_Parent Class_ Description Icon_ IconIndex";
        let names = self.database.table("ProgId", columns)?;
        let first = |name: &str| {
            let mut name = name.to_owned();
            // A name that is always that of the newest one stands above that one.
            for _ in 0..names.len() {
                match names.iter().find(|row| row.text(1) == name) {
                    Some(row) if !row.text(2).is_empty() => name = row.text(2),
                    _ => break,
                }
            }
            name
        };
        for row in &names {
            let name = row.text(1);
            let top = first(&name);
            let class = (names.iter())
                .find(|row| row.text(1) == top)
                .map(|row| row.text(3))
                .unwrap_or_default();
            let component = classes
                .iter()
                .filter(|one| one.text(1) == class)
                .chain(endings.iter().filter(|one| one.text(1) == top))
                .find_map(|one| self.component(&one.text(2)));
            let Some(component) = component else {
                continue;
            };
            self.write_class(component, &name, None, &row.text(4))?;
            if !class.is_empty() {
                self.write_class(component, &format!(r"{name}\CLSID"), None, &class)?;
            }
            if name != top {
                self.write_class(component, &format!(r"{name}\CurVer"), None, &top)?;
                let independent = format!(r"CLSID\{class}\VersionIndependentProgID");
                if !class.is_empty() {
                    self.write_class(component, &independent, None, &name)?;
                }
            }
            if let Some(icon) = self.icon(&row.text(5), row.number(6))? {
                self.write_class(component, &format!(r"{name}\DefaultIcon"), None, &icon)?;
            }
        }
        Ok(())
    }

    /// The endings of files, and what can be done with each kind.
    pub fn register_endings(&self) -> Result<()> {
        let mut verbs = self
            .database
            .table("Verb", "Extension_ Verb Sequence Command Argument")?;
        verbs.sort_by_key(|row| row.number(3).unwrap_or(i32::MAX));
        for row in (self.database).table("Extension", "Extension Component_ ProgId_ MIME_")? {
            let Some(component) = self.component(&row.text(2)) else {
                continue;
            };
            let (ending, name, content) = (row.text(1), row.text(3), row.text(4));
            let key = format!(".{ending}");
            self.write_class(component, &key, None, &name)?;
            if !content.is_empty() {
                self.write_class(component, &key, Some("Content Type"), &content)?;
            }
            let program = self.key_path(component)?.unwrap_or_default();
            // Without a name for the kind, the ending itself has what can be done.
            let kind = if name.is_empty() { &key } else { &name };
            let shell = format!(r"{kind}\shell");
            for (at, verb) in (verbs.iter())
                .filter(|verb| verb.text(1) == ending)
                .enumerate()
            {
                let word = verb.text(2);
                if at == 0 && verb.number(3).is_some() {
                    self.write_class(component, &shell, None, &word)?;
                }
                let shown = self.session.format(&verb.text(4))?;
                if !shown.is_empty() {
                    self.write_class(component, &format!(r"{shell}\{word}"), None, &shown)?;
                }
                let arguments = self.session.format(&verb.text(5))?;
                let line = format!("\"{program}\" {arguments}");
                let command = format!(r"{shell}\{word}\command");
                self.write_class(component, &command, None, line.trim_end())?;
            }
        }
        Ok(())
    }

    pub fn register_content(&self) -> Result<()> {
        let endings = self.database.table("Extension", "Extension Component_")?;
        for row in self
            .database
            .table("MIME", "ContentType Extension_ CLSID")?
        {
            let ending = row.text(2);
            let component = (endings.iter())
                .filter(|one| one.text(1) == ending)
                .find_map(|one| self.component(&one.text(2)));
            let Some(component) = component else {
                continue;
            };
            let key = format!(r"MIME\Database\Content Type\{}", row.text(1));
            self.write_class(component, &key, Some("Extension"), &format!(".{ending}"))?;
            let class = row.text(3);
            if !class.is_empty() {
                self.write_class(component, &key, Some("CLSID"), &class)?;
            }
        }
        Ok(())
    }

    pub fn register_type_libraries(&self) -> Result<()> {
        for row in self.database.table("TypeLib", "Component_")? {
            let Some(component) = self.component(&row.text(1)) else {
                continue;
            };
            if let Some(path) = self.key_path(component)? {
                // SAFETY: the path ends with a zero.
                unsafe { LoadTypeLibEx(&HSTRING::from(&path), REGKIND_REGISTER) }
                    .map_err(|why| format!("registering {path}: {why}"))?;
            }
        }
        Ok(())
    }

    /// Has each library that can write its own keys do so.
    pub fn have_libraries_register(&self) -> Result<()> {
        for row in self.database.table("SelfReg", "File_")? {
            let Some(path) = self.installed_file(&row.text(1))? else {
                continue;
            };
            let system = self.session.property("WindowsFolder");
            let folder = if is_narrow(Path::new(&path)) {
                "SysWOW64"
            } else {
                "System32"
            };
            let register = Path::new(&system).join(folder).join("regsvr32.exe");
            let ended = Command::new(&register).args(["/s", &path]).status();
            let ended = ended.map_err(|why| format!("starting {}: {why}", register.display()))?;
            if !ended.success() {
                // The service only says so as well, and goes on.
                eprintln!("{path} did not register itself: {ended}");
            }
        }
        Ok(())
    }

    /// The icon `name` of the package as a key names it.
    fn icon(&self, name: &str, number: Option<i32>) -> Result<Option<String>> {
        let path = self.icon_file(name)?;
        Ok(path.map(|path| format!("{path},{}", number.unwrap_or(0))))
    }
}
