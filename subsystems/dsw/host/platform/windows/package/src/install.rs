//! The actions of a package, in the order it gives them.
//!
//! The service goes through them, writes down what changes the computer, and does that when it comes
//! to the end. Here each is done at its place: the order is the same, and there is nothing to take
//! back when one fails, since the app is then removed whole. What a package brings for taking back
//! is left out, and what it does after success comes last.

use std::cell::{Cell, OnceCell, RefCell};
use std::collections::BTreeMap;
use std::path::PathBuf;

use crate::asked::Asked;
use crate::msi::{Database, Result, Session};

/// What a package installs together, or not at all.
pub struct Component {
    pub directory: String,
    attributes: i32,
    key: String,
}

impl Component {
    /// Whether its keys are those programs of 64 bits see.
    pub fn is_wide(&self) -> bool {
        self.attributes & 0x100 != 0
    }

    /// The file that stands for it, when that is a file and no key.
    fn key_file(&self) -> Option<&str> {
        (self.attributes & (0x4 | 0x20) == 0 && !self.key.is_empty()).then_some(self.key.as_str())
    }
}

/// How the installation goes on after an action.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Next {
    GoOn,
    /// The package says that nothing more is to do.
    Enough,
}

pub struct Installation {
    /// The package that was asked for, which files may be beside.
    pub package: String,
    /// The one that is read: a copy, when transforms change it.
    pub opened: String,
    pub database: Database,
    pub session: Session,
    pub temporary: Temporary,
    /// Whether the folders and what is installed are worked out.
    pub costed: Cell<bool>,
    components: OnceCell<BTreeMap<String, Component>>,
    /// The package's own actions that come after success, and what each is told.
    pub at_the_end: RefCell<Vec<(String, String)>>,
}

/// A folder for files of this installation alone, which goes with this value.
pub struct Temporary {
    folder: PathBuf,
    count: Cell<u32>,
}

impl Temporary {
    fn new() -> Result<Temporary> {
        let folder = std::env::temp_dir().join(format!("dsw-package-{}", std::process::id()));
        std::fs::create_dir_all(&folder)
            .map_err(|why| format!("making {}: {why}", folder.display()))?;
        Ok(Temporary {
            folder,
            count: Cell::new(0),
        })
    }

    /// A path nothing is at yet.
    pub fn path(&self, ending: &str) -> PathBuf {
        self.count.set(self.count.get() + 1);
        self.folder.join(format!("{}{ending}", self.count.get()))
    }
}

impl Drop for Temporary {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.folder);
    }
}

/// What the service does for a product that is there already, and for the list it keeps of all. The
/// app is new, and the list is not the sandbox's.
const NOTHING_TO_DO: [&str; 46] = [
    "AllocateRegistrySpace",
    "BindImage",
    "DeleteServices",
    "DisableRollback",
    "FindRelatedProducts",
    "ForceReboot",
    "InstallExecute",
    "InstallExecuteAgain",
    "InstallInitialize",
    "InstallValidate",
    "MigrateFeatureStates",
    "MsiConfigureServices",
    "MsiUnpublishAssemblies",
    "PatchFiles",
    "ProcessComponents",
    "PublishComponents",
    "PublishFeatures",
    "PublishProduct",
    "RegisterComPlus",
    "RegisterProduct",
    "RegisterUser",
    "RemoveDuplicateFiles",
    "RemoveEnvironmentStrings",
    "RemoveExistingProducts",
    "RemoveFiles",
    "RemoveFolders",
    "RemoveIniValues",
    "RemoveODBC",
    "RemoveRegistryValues",
    "RemoveShortcuts",
    "ScheduleReboot",
    "SelfUnregModules",
    "SetODBCFolders",
    "StartServices",
    "StopServices",
    "UnpublishComponents",
    "UnpublishFeatures",
    "UnpublishProduct",
    "UnregisterClassInfo",
    "UnregisterComPlus",
    "UnregisterExtensionInfo",
    "UnregisterFonts",
    "UnregisterMIMEInfo",
    "UnregisterProgIdInfo",
    "UnregisterTypeLibraries",
    "InstallAdminPackage",
];

pub fn install(asked: &Asked) -> Result<()> {
    let package = std::path::absolute(&asked.package)
        .map_err(|why| format!("finding {}: {why}", asked.package))?;
    let package = package.to_string_lossy().into_owned();
    let temporary = Temporary::new()?;
    let transforms = (asked.properties.iter())
        .find(|(name, value)| name == "TRANSFORMS" && !value.is_empty())
        .map(|(_, value)| value.as_str());
    let opened = match transforms {
        Some(names) => transformed(&package, names, &temporary)?,
        None => package.clone(),
    };
    let session = Session::open(&opened)?;
    // The container is the app's alone, and its installer may do everything there.
    for name in ["Privileged", "AdminUser"] {
        session.set(name, "1");
    }
    for (name, value) in &asked.properties {
        session.set(name, value);
    }
    // The package leaves open for whom it installs: for everyone where that may be, as here.
    if session.property("ALLUSERS") == "2" {
        let user_alone = session.property("MSIINSTALLPERUSER") == "1";
        session.set("ALLUSERS", if user_alone { "" } else { "1" });
    }
    Installation {
        package,
        opened,
        database: session.database(),
        session,
        temporary,
        costed: Cell::new(false),
        components: OnceCell::new(),
        at_the_end: RefCell::new(Vec::new()),
    }
    .run()
}

/// A copy of `package` with the changes of `names`: files beside the package, or `:` and the name of
/// one it has in itself.
fn transformed(package: &str, names: &str, temporary: &Temporary) -> Result<String> {
    let copy = temporary.path(".msi");
    std::fs::copy(package, &copy).map_err(|why| format!("copying {package}: {why}"))?;
    let copy = copy.to_string_lossy().into_owned();
    let beside = std::path::Path::new(package);
    let database = Database::change(&copy)?;
    for name in names.trim_start_matches(['@', '|']).split(';') {
        let name = match name.trim() {
            "" => continue,
            inside if inside.starts_with(':') => inside.to_owned(),
            file => beside.with_file_name(file).to_string_lossy().into_owned(),
        };
        database.transform(&name)?;
    }
    database.commit()?;
    Ok(copy)
}

impl Installation {
    /// Where the files of the folder `directory` are that lie beside the package.
    pub fn source(&self, directory: &str) -> Result<PathBuf> {
        let folder = PathBuf::from(self.session.source(directory)?);
        // The library knows the folder of the copy.
        let folders = [&self.opened, &self.package].map(|path| std::path::Path::new(path).parent());
        if let [Some(copy), Some(package)] = folders {
            if let Ok(rest) = folder.strip_prefix(copy) {
                return Ok(package.join(rest));
            }
        }
        Ok(folder)
    }

    fn run(&self) -> Result<()> {
        let sequence = self.database.select(
            "SELECT `Action`,`Condition` FROM `InstallExecuteSequence` \
             WHERE `Sequence`>0 ORDER BY `Sequence`",
            &[],
        )?;
        for step in sequence {
            if self.session.holds(&step.text(2))? && self.act(&step.text(1))? == Next::Enough {
                break;
            }
        }
        Ok(())
    }

    fn act(&self, action: &str) -> Result<Next> {
        match action {
            "LaunchConditions" => self.may_run()?,
            "AppSearch" | "CCPSearch" | "RMCCPSearch" | "ValidateProductID"
            | "IsolateComponents" | "ResolveSource" | "CostInitialize" | "FileCost" => {
                self.session.act(action)?
            }
            "CostFinalize" => {
                self.session.act(action)?;
                self.session.choose()?;
                self.costed.set(true);
            }
            "CreateFolders" => self.make_folders()?,
            "InstallFiles" => self.install_files()?,
            "DuplicateFiles" => self.duplicate_files()?,
            "MoveFiles" => self.move_files()?,
            "WriteRegistryValues" => self.write_registry()?,
            "WriteIniValues" => self.write_ini()?,
            "WriteEnvironmentStrings" => self.write_environment()?,
            "RegisterFonts" => self.register_fonts()?,
            "RegisterClassInfo" => self.register_classes()?,
            "RegisterProgIdInfo" => self.register_names()?,
            "RegisterExtensionInfo" => self.register_endings()?,
            "RegisterMIMEInfo" => self.register_content()?,
            "RegisterTypeLibraries" => self.register_type_libraries()?,
            "SelfRegModules" => self.have_libraries_register()?,
            "CreateShortcuts" => self.make_shortcuts()?,
            "InstallServices" => self.install_services()?,
            "MsiPublishAssemblies" => self.name_shared_assemblies()?,
            "InstallODBC" => self.refuse_database_drivers()?,
            "InstallFinalize" => {
                for (action, told) in self.at_the_end.take() {
                    self.finish(&action, &told)?;
                }
            }
            action if NOTHING_TO_DO.contains(&action) => {}
            action => return self.do_own(action),
        }
        Ok(Next::GoOn)
    }

    fn may_run(&self) -> Result<()> {
        for one in (self.database).table("LaunchCondition", "Condition Description")? {
            if !self.session.holds(&one.text(1))? {
                return Err(self.session.format(&one.text(2))?);
            }
        }
        Ok(())
    }

    /// They run in every program of the computer that asks a database, by the system's own list.
    fn refuse_database_drivers(&self) -> Result<()> {
        for row in self
            .database
            .table("ODBCDriver", "Component_ Description")?
        {
            if self.component(&row.text(1)).is_some() {
                return Err(format!(
                    "the package installs {}, a driver of databases for the whole computer",
                    row.text(2)
                ));
            }
        }
        Ok(())
    }

    /// An assembly that every program shares is the system's, and the app can add none. It may run
    /// all the same: the system has many of them itself.
    fn name_shared_assemblies(&self) -> Result<()> {
        for row in (self.database).table("MsiAssembly", "Component_ File_Application")? {
            let is_shared = row.text(2).is_empty();
            if let Some(component) = self.component(&row.text(1)).filter(|_| is_shared) {
                eprintln!(
                    "not added to the assemblies of the system: {}",
                    self.key_path(component)?.unwrap_or_default()
                );
            }
        }
        Ok(())
    }

    /// The component `name`, when it is installed.
    pub fn component(&self, name: &str) -> Option<&Component> {
        self.components
            .get_or_init(|| {
                let rows = self
                    .database
                    .table("Component", "Component Directory_ Attributes KeyPath")
                    .unwrap_or_default();
                rows.iter()
                    .filter(|row| self.session.installs(&row.text(1)))
                    .map(|row| {
                        let component = Component {
                            directory: row.text(2),
                            attributes: row.number(3).unwrap_or(0),
                            key: row.text(4),
                        };
                        (row.text(1), component)
                    })
                    .collect()
            })
            .get(name)
    }

    /// The file that stands for `component`.
    pub fn key_path(&self, component: &Component) -> Result<Option<String>> {
        component
            .key_file()
            .map(|file| self.session.format(&format!("[#{file}]")))
            .transpose()
    }

    /// Where the file `key` of the package is, when it is installed.
    pub fn installed_file(&self, key: &str) -> Result<Option<String>> {
        let rows =
            (self.database).select("SELECT `Component_` FROM `File` WHERE `File`=?", &[key])?;
        let is_there = rows
            .first()
            .is_some_and(|row| self.component(&row.text(1)).is_some());
        is_there
            .then(|| self.session.format(&format!("[#{key}]")))
            .transpose()
    }

    /// Whether the app is installed for every user of the computer it sees.
    pub fn for_everyone(&self) -> bool {
        self.session.property("ALLUSERS") == "1"
    }

    /// Writes what is called `name` in `table`, one of those that hold files, to a new file.
    pub fn unpack(&self, table: &str, name: &str, ending: &str) -> Result<PathBuf> {
        let query = format!("SELECT `Data` FROM `{table}` WHERE `Name`=?");
        let rows = self.database.select(&query, &[name])?;
        let row = rows
            .first()
            .ok_or_else(|| format!("the package has no {name} in {table}"))?;
        let path = self.temporary.path(ending);
        let mut out = std::fs::File::create(&path)
            .map_err(|why| format!("writing {}: {why}", path.display()))?;
        row.save(1, &mut out)?;
        Ok(path)
    }
}

/// The long one of the two names a package gives a file: `SHORT~1.TXT|A long name.txt`.
pub fn long_name(name: &str) -> &str {
    name.split_once('|').map_or(name, |(_, long)| long)
}

/// The short one, under which a package of the old kind has the file beside it.
pub fn short_name(name: &str) -> &str {
    name.split_once('|').map_or(name, |(short, _)| short)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn w_fr11_a_file_of_a_package_has_its_long_name() {
        let both = "READM~1.TXT|Read me first.txt";
        assert_eq!(long_name(both), "Read me first.txt");
        assert_eq!(short_name(both), "READM~1.TXT");
        assert_eq!(long_name("app.exe"), "app.exe");
    }

    #[test]
    fn w_fr11_a_component_stands_for_a_file_or_a_key() {
        let component = |attributes, key: &str| Component {
            directory: String::new(),
            attributes,
            key: key.into(),
        };
        assert_eq!(component(0, "app.exe").key_file(), Some("app.exe"));
        assert_eq!(component(4, "key").key_file(), None);
        assert_eq!(component(0, "").key_file(), None);
        assert!(component(0x100, "").is_wide());
    }
}
