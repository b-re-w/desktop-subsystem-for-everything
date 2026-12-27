//! Makes a package of the system's installer (`.msi`) that installs the probe, for the tests that install it
//! in the guest, and sees that the system's own reader takes it for one.
#![cfg(windows)]

use std::fs;
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::ptr::{null, null_mut};

use windows_sys::Win32::System::ApplicationInstallationAndServicing::{
    MsiCloseHandle, MsiCreateRecord, MsiDatabaseCommit, MsiDatabaseOpenViewW,
    MsiGetSummaryInformationW, MsiOpenDatabaseW, MsiOpenPackageExW, MsiRecordSetInteger,
    MsiRecordSetStreamW, MsiRecordSetStringW, MsiSetInternalUI, MsiSummaryInfoPersist,
    MsiSummaryInfoSetPropertyW, MsiViewExecute, INSTALLUILEVEL_NONE, MSIHANDLE,
};

pub struct Package {
    /// The probe, which it installs as a program.
    pub program: PathBuf,
    /// The library it has called while it installs.
    pub library: PathBuf,
    /// Whether its files are in a cabinet beside it, and not in itself.
    pub beside: bool,
    /// What its values end with.
    pub value_end: &'static str,
    /// What must hold for it to install.
    pub condition: &'static str,
}

enum Cell<'a> {
    None,
    Text(&'a str),
    Number(i32),
    File(&'a Path),
}
use Cell::{File, None as Empty, Number, Text};

fn wide(text: impl AsRef<std::ffi::OsStr>) -> Vec<u16> {
    text.as_ref().encode_wide().chain([0]).collect()
}

struct Handle(MSIHANDLE);

impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: the handle is this value's own.
        unsafe { MsiCloseHandle(self.0) };
    }
}

impl Handle {
    fn run(&self, query: &str, cells: &[Cell]) {
        let letters = wide(query);
        // SAFETY: every text ends with a zero, and every handle is open.
        unsafe {
            let record = Handle(MsiCreateRecord(cells.len() as u32));
            for (at, cell) in cells.iter().enumerate() {
                let at = at as u32 + 1;
                let code = match cell {
                    Empty => 0,
                    Text(text) => MsiRecordSetStringW(record.0, at, wide(text).as_ptr()),
                    Number(number) => MsiRecordSetInteger(record.0, at, *number),
                    File(path) => MsiRecordSetStreamW(record.0, at, wide(path).as_ptr()),
                };
                assert_eq!(code, 0, "{query}: field {at}");
            }
            let mut view = 0;
            let code = MsiDatabaseOpenViewW(self.0, letters.as_ptr(), &mut view);
            assert_eq!(code, 0, "{query}");
            let view = Handle(view);
            assert_eq!(MsiViewExecute(view.0, record.0), 0, "{query}");
        }
    }

    fn insert(&self, table: &str, columns: &[&str], cells: &[Cell]) {
        let marks = vec!["?"; columns.len()].join(",");
        let columns = columns.join("`,`");
        let query = format!("INSERT INTO `{table}` (`{columns}`) VALUES ({marks})");
        self.run(&query, cells);
    }

    /// Makes `table`, whose first column names each row unless `keys` says how many do. A column is
    /// its name and its kind.
    fn table(&self, table: &str, keys: usize, columns: &[(&str, &str)], rows: &[&[Cell]]) {
        let names: Vec<&str> = columns.iter().map(|(name, _)| *name).collect();
        let columns: Vec<String> = columns
            .iter()
            .map(|(name, kind)| format!("`{name}` {kind}"))
            .collect();
        let keys = names[..keys].join("`,`");
        let columns = columns.join(", ");
        self.run(
            &format!("CREATE TABLE `{table}` ({columns} PRIMARY KEY `{keys}`)"),
            &[],
        );
        for row in rows {
            self.insert(table, &names, row);
        }
    }
}

const ID: &str = "CHAR(72) NOT NULL";
const TEXT: &str = "CHAR(255)";
const LONG_TEXT: &str = "CHAR(0)";
const NUMBER: &str = "SHORT";

/// The actions of a package, in their order.
const ACTIONS: [&str; 16] = [
    "LaunchConditions",
    "ValidateProductID",
    "CostInitialize",
    "FileCost",
    "CostFinalize",
    "InstallValidate",
    "InstallInitialize",
    "ProcessComponents",
    "Script",
    "AskProbe",
    "InstallFiles",
    "CreateShortcuts",
    "WriteRegistryValues",
    "WriteEnvironmentStrings",
    "PublishProduct",
    "InstallFinalize",
];

impl Package {
    /// Writes the package to `folder`, and gives its path.
    pub fn write(&self, folder: &Path) -> PathBuf {
        // The file is called in the cabinet what the package calls it.
        let program = folder.join("probe.exe");
        fs::copy(&self.program, &program).unwrap();
        let cabinet = folder.join("probe.cab");
        let packed = Command::new("makecab")
            .args([&program, &cabinet])
            .output()
            .unwrap();
        assert!(packed.status.success(), "{packed:?}");
        let size = fs::metadata(&program).unwrap().len() as i32;
        fs::remove_file(&program).unwrap();

        let path = folder.join("Probe Package.msi");
        let mut database = 0;
        // SAFETY: the path ends with a zero. The third way to open one makes it.
        let code =
            unsafe { MsiOpenDatabaseW(wide(&path).as_ptr(), 3 as *const u16, &mut database) };
        assert_eq!(code, 0);
        let database = Handle(database);
        self.fill(&database, size, &cabinet);
        // SAFETY: the database is open.
        assert_eq!(unsafe { MsiDatabaseCommit(database.0) }, 0);
        drop(database);
        if !self.beside {
            fs::remove_file(&cabinet).unwrap();
        }
        opens(&path);
        path
    }

    fn fill(&self, database: &Handle, size: i32, cabinet: &Path) {
        summarize(database);
        database.table(
            "Property",
            1,
            &[("Property", ID), ("Value", "CHAR(0) NOT NULL")],
            &[
                &[
                    Text("ProductCode"),
                    Text("{2F0C8A35-3B5C-4C53-9A0E-6B1D6B0F1A11}"),
                ],
                &[Text("ProductName"), Text("DSW Probe")],
                &[Text("ProductVersion"), Text("1.0.0")],
                &[Text("ProductLanguage"), Text("1033")],
                &[Text("Manufacturer"), Text("ThisIsThePy")],
                &[Text("ALLUSERS"), Text("1")],
            ],
        );
        database.table(
            "Directory",
            1,
            &[
                ("Directory", ID),
                ("Directory_Parent", "CHAR(72)"),
                ("DefaultDir", "CHAR(255) NOT NULL"),
            ],
            &[
                &[Text("TARGETDIR"), Empty, Text("SourceDir")],
                &[Text("ProgramFiles64Folder"), Text("TARGETDIR"), Text(".")],
                &[Text("ProgramMenuFolder"), Text("TARGETDIR"), Text(".")],
                &[
                    Text("INSTALLDIR"),
                    Text("ProgramFiles64Folder"),
                    Text("DSWPRO~1|DSW Probe"),
                ],
            ],
        );
        database.table(
            "Component",
            1,
            &[
                ("Component", ID),
                ("ComponentId", "CHAR(38)"),
                ("Directory_", ID),
                ("Attributes", "SHORT NOT NULL"),
                ("Condition", TEXT),
                ("KeyPath", "CHAR(72)"),
            ],
            &[&[
                Text("Probe"),
                Text("{2F0C8A35-3B5C-4C53-9A0E-6B1D6B0F1A12}"),
                Text("INSTALLDIR"),
                Number(0x100),
                Empty,
                Text("probe.exe"),
            ]],
        );
        database.table(
            "Feature",
            1,
            &[
                ("Feature", "CHAR(38) NOT NULL"),
                ("Feature_Parent", "CHAR(38)"),
                ("Title", "CHAR(64)"),
                ("Description", TEXT),
                ("Display", NUMBER),
                ("Level", "SHORT NOT NULL"),
                ("Directory_", "CHAR(72)"),
                ("Attributes", "SHORT NOT NULL"),
            ],
            &[&[
                Text("Main"),
                Empty,
                Text("Main"),
                Empty,
                Number(1),
                Number(1),
                Empty,
                Number(0),
            ]],
        );
        database.table(
            "FeatureComponents",
            2,
            &[("Feature_", "CHAR(38) NOT NULL"), ("Component_", ID)],
            &[&[Text("Main"), Text("Probe")]],
        );
        database.table(
            "File",
            1,
            &[
                ("File", ID),
                ("Component_", ID),
                ("FileName", "CHAR(255) NOT NULL"),
                ("FileSize", "LONG NOT NULL"),
                ("Version", "CHAR(72)"),
                ("Language", "CHAR(20)"),
                ("Attributes", NUMBER),
                ("Sequence", "SHORT NOT NULL"),
            ],
            &[&[
                Text("probe.exe"),
                Text("Probe"),
                Text("probe.exe"),
                Number(size),
                Empty,
                Empty,
                Empty,
                Number(1),
            ]],
        );
        let inside = if self.beside {
            "probe.cab"
        } else {
            database.insert(
                "_Streams",
                &["Name", "Data"],
                &[Text("probe.cab"), File(cabinet)],
            );
            "#probe.cab"
        };
        database.table(
            "Media",
            1,
            &[
                ("DiskId", "SHORT NOT NULL"),
                ("LastSequence", "SHORT NOT NULL"),
                ("DiskPrompt", "CHAR(64)"),
                ("Cabinet", TEXT),
                ("VolumeLabel", "CHAR(32)"),
                ("Source", "CHAR(72)"),
            ],
            &[&[Number(1), Number(1), Empty, Text(inside), Empty, Empty]],
        );
        self.fill_actions(database);
    }

    fn fill_actions(&self, database: &Handle) {
        let key = Text(r"SOFTWARE\DSW Probe");
        // From the library, and from the script or who installs the package.
        let text = format!("[FOUND]{}", self.value_end);
        let value = |id, root, key| {
            [
                Text(id),
                Number(root),
                key,
                Text("Installed"),
                Text(&text),
                Text("Probe"),
            ]
        };
        database.table(
            "Registry",
            1,
            &[
                ("Registry", ID),
                ("Root", "SHORT NOT NULL"),
                ("Key", "CHAR(255) NOT NULL"),
                ("Name", TEXT),
                ("Value", LONG_TEXT),
                ("Component_", ID),
            ],
            &[
                &value("machine", 2, key),
                &value("user", 1, Text(r"SOFTWARE\DSW Probe")),
            ],
        );
        // Of everyone: one of its own, and one more folder of programs.
        database.table(
            "Environment",
            1,
            &[
                ("Environment", ID),
                ("Name", "CHAR(255) NOT NULL"),
                ("Value", TEXT),
                ("Component_", ID),
            ],
            &[
                &[
                    Text("own"),
                    Text("=-*DSW_PROBE"),
                    Text("[INSTALLDIR]"),
                    Text("Probe"),
                ],
                &[
                    Text("path"),
                    Text("=-*Path"),
                    Text("[~];[INSTALLDIR]"),
                    Text("Probe"),
                ],
            ],
        );
        database.table(
            "Shortcut",
            1,
            &[
                ("Shortcut", ID),
                ("Directory_", ID),
                ("Name", "CHAR(128) NOT NULL"),
                ("Component_", ID),
                ("Target", ID),
                ("Arguments", TEXT),
                ("Description", TEXT),
                ("Hotkey", NUMBER),
                ("Icon_", "CHAR(72)"),
                ("IconIndex", NUMBER),
                ("ShowCmd", NUMBER),
                ("WkDir", "CHAR(72)"),
            ],
            &[&[
                Text("probe"),
                Text("ProgramMenuFolder"),
                Text("DSWPRO~1|DSW Probe"),
                Text("Probe"),
                Text("[#probe.exe]"),
                Text("installed"),
                Empty,
                Empty,
                Empty,
                Empty,
                Empty,
                Text("INSTALLDIR"),
            ]],
        );
        database.table(
            "Binary",
            1,
            &[("Name", ID), ("Data", "OBJECT NOT NULL")],
            &[&[Text("library"), File(&self.library)]],
        );
        database.table(
            "CustomAction",
            1,
            &[
                ("Action", ID),
                ("Type", "SHORT NOT NULL"),
                ("Source", "CHAR(72)"),
                ("Target", TEXT),
            ],
            &[
                &[
                    Text("Script"),
                    Number(38),
                    Empty,
                    Text("Session.Property(\"SCRIPTED\") = \"be\""),
                ],
                &[
                    Text("AskProbe"),
                    Number(1),
                    Text("library"),
                    Text("AskProbe"),
                ],
                // Among what changes the computer, with the rights of the system.
                &[
                    Text("DoProbe"),
                    Number(1 | 0x400 | 0x800),
                    Text("library"),
                    Text("DoProbe"),
                ],
            ],
        );
        database.table(
            "LaunchCondition",
            1,
            &[
                ("Condition", "CHAR(255) NOT NULL"),
                ("Description", "CHAR(255) NOT NULL"),
            ],
            &[&[Text(self.condition), Text("[ProductName] does not fit")]],
        );
        let columns = [("Action", ID), ("Condition", TEXT), ("Sequence", NUMBER)];
        database.table("InstallExecuteSequence", 1, &columns, &[]);
        for (at, action) in ACTIONS.iter().enumerate() {
            database.insert(
                "InstallExecuteSequence",
                &columns.map(|(name, _)| name),
                &[Text(action), Empty, Number(at as i32 * 10 + 10)],
            );
        }
    }
}

/// The host itself takes the package at `path` for one, so what a test finds in the guest is the guest's
/// doing.
fn opens(path: &Path) {
    let _com = dsx_base::com_apartment::ComApartment::enter();
    let mut session = 0;
    // SAFETY: the path ends with a zero, and no window is named. The product is one that changes
    // nothing of the computer.
    let code = unsafe {
        MsiSetInternalUI(INSTALLUILEVEL_NONE, null_mut());
        MsiOpenPackageExW(wide(path).as_ptr(), 1, &mut session)
    };
    assert_eq!(code, 0, "the host opens no such package");
    drop(Handle(session));
}

/// What the package says of itself before anything reads its tables.
fn summarize(database: &Handle) {
    let (template, version) = if cfg!(target_arch = "aarch64") {
        ("Arm64;1033", 500)
    } else {
        ("x64;1033", 200)
    };
    const NUMBER: u32 = 3;
    const TEXT: u32 = 30;
    let mut summary = 0;
    // SAFETY: every text ends with a zero, and every handle is open.
    unsafe {
        let code = MsiGetSummaryInformationW(database.0, null(), 8, &mut summary);
        assert_eq!(code, 0);
        let summary = Handle(summary);
        let set = |property, kind, number, text: &str| {
            let text = wide(text);
            let code = MsiSummaryInfoSetPropertyW(
                summary.0,
                property,
                kind,
                number,
                null_mut(),
                text.as_ptr(),
            );
            assert_eq!(code, 0, "property {property}");
        };
        set(2, TEXT, 0, "Installation Database");
        set(3, TEXT, 0, "DSW Probe");
        set(4, TEXT, 0, "ThisIsThePy");
        set(7, TEXT, 0, template);
        set(9, TEXT, 0, "{2F0C8A35-3B5C-4C53-9A0E-6B1D6B0F1A13}");
        set(14, NUMBER, version, "");
        // Its files are packed.
        set(15, NUMBER, 2, "");
        assert_eq!(MsiSummaryInfoPersist(summary.0), 0);
    }
}

/// What the workspace's build left beside the probe.
fn built(name: &str) -> PathBuf {
    let path = Path::new(env!("CARGO_BIN_EXE_dsw-probe")).with_file_name(name);
    assert!(path.is_file(), "no {}: build the workspace", path.display());
    path
}

#[test]
fn x_fr34_the_package_of_the_tests_is_one_that_the_system_installs() {
    for beside in [false, true] {
        let name = format!("dsw-package-{}-{beside}", std::process::id());
        let folder = std::env::temp_dir().join(name);
        fs::create_dir_all(&folder).unwrap();
        let package = Package {
            program: built("dsw-probe.exe"),
            library: built("dsw_probe_action.dll"),
            beside,
            value_end: "[SCRIPTED]",
            condition: "1",
        };
        let path = package.write(&folder);
        assert!(path.is_file() && folder.join("probe.cab").exists() == beside);
        fs::remove_dir_all(folder).unwrap();
    }
}
