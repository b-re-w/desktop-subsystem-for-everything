//! The host's own reader of packages, `msi.dll`, as far as it works without its service.
//!
//! The service installs packages, and works outside of every container. But it only comes in when
//! something is installed: the library reads a package by itself, and for a product that is said not
//! to touch the computer (`MSIOPENPACKAGEFLAGS_IGNOREMACHINESTATE`) it also works out its folders,
//! conditions and texts. So those mean here what they mean to the service.

use std::ptr::{null, null_mut};

use windows_sys::core::PCWSTR;
use windows_sys::Win32::Foundation::{ERROR_MORE_DATA, ERROR_NO_MORE_ITEMS};
use windows_sys::Win32::System::ApplicationInstallationAndServicing::*;

pub type Result<T> = std::result::Result<T, String>;

/// Without a computer's state: nothing of what is installed is asked, and nothing can be changed.
const IGNORE_MACHINE_STATE: u32 = 1;
/// The answers to a condition.
const FALSE: i32 = 0;
const ERROR: i32 = 3;

pub fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

pub fn said(code: u32) -> std::io::Error {
    std::io::Error::from_raw_os_error(code as i32)
}

/// What the library says of a call that failed, and what it was for.
fn check(code: u32, doing: impl FnOnce() -> String) -> Result<()> {
    match code {
        0 => Ok(()),
        code => Err(format!("{}: {}", doing(), said(code))),
    }
}

/// What the library keeps of its last call that failed, in its own numbers; empty when nothing.
fn last_error() -> String {
    // SAFETY: the call takes nothing, and gives none when there is nothing.
    let record = Record(Handle(unsafe { MsiGetLastErrorRecord() }));
    if record.0 .0 == 0 {
        return String::new();
    }
    // SAFETY: the record is open.
    let fields = unsafe { MsiRecordGetFieldCount(record.0 .0) };
    let fields: Vec<String> = (1..=fields).map(|field| record.text(field)).collect();
    format!(" ({})", fields.join(", "))
}

/// A text the library writes into a room that may be too small at first.
fn read_text(read: impl Fn(*mut u16, *mut u32) -> u32) -> std::result::Result<String, u32> {
    let mut room = vec![0u16; 256];
    loop {
        let mut length = room.len() as u32;
        match read(room.as_mut_ptr(), &mut length) {
            0 => return Ok(String::from_utf16_lossy(&room[..length as usize])),
            ERROR_MORE_DATA => room = vec![0; length as usize + 1],
            code => return Err(code),
        }
    }
}

struct Handle(MSIHANDLE);

impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: the handle is this value's own.
        unsafe { MsiCloseHandle(self.0) };
    }
}

pub struct Record(Handle);

impl Record {
    pub fn new(fields: u32) -> Record {
        // SAFETY: the call takes a number.
        Record(Handle(unsafe { MsiCreateRecord(fields) }))
    }

    pub fn of(texts: &[&str]) -> Record {
        let record = Record::new(texts.len() as u32);
        for (at, text) in texts.iter().enumerate() {
            record.set(at as u32 + 1, text);
        }
        record
    }

    pub fn set(&self, field: u32, text: &str) {
        let text = wide(text);
        // SAFETY: the text ends with a zero.
        unsafe { MsiRecordSetStringW(self.0 .0, field, text.as_ptr()) };
    }

    /// The field, counted from 1; empty when there is nothing in it.
    pub fn text(&self, field: u32) -> String {
        // SAFETY: the room is as long as said.
        read_text(|room, length| unsafe { MsiRecordGetStringW(self.0 .0, field, room, length) })
            .unwrap_or_default()
    }

    /// `None` when there is nothing in the field.
    pub fn number(&self, field: u32) -> Option<i32> {
        // SAFETY: the calls take numbers.
        unsafe {
            (MsiRecordIsNull(self.0 .0, field) == 0)
                .then(|| MsiRecordGetInteger(self.0 .0, field))
                .filter(|number| *number != i32::MIN)
        }
    }

    /// Writes the stream in `field` to `out`.
    pub fn save(&self, field: u32, out: &mut impl std::io::Write) -> Result<()> {
        let mut room = vec![0u8; 1 << 16];
        loop {
            let mut length = room.len() as u32;
            // SAFETY: the room is as long as said.
            let code =
                unsafe { MsiRecordReadStream(self.0 .0, field, room.as_mut_ptr(), &mut length) };
            check(code, || "reading a file of the package".into())?;
            if length == 0 {
                return Ok(());
            }
            out.write_all(&room[..length as usize])
                .map_err(|why| format!("writing a file of the package: {why}"))?;
        }
    }
}

pub struct Database(Handle);

impl Database {
    /// Opens the file `path`, to read it.
    pub fn open(path: &str) -> Result<Database> {
        // `MSIDBOPEN_READONLY`: no name at all.
        Database::of(path, null())
    }

    /// Opens the file `path`, to change it.
    pub fn change(path: &str) -> Result<Database> {
        // `MSIDBOPEN_TRANSACT`: a number in place of a name.
        Database::of(path, 1 as PCWSTR)
    }

    fn of(path: &str, how: PCWSTR) -> Result<Database> {
        let letters = wide(path);
        let mut database = 0;
        // SAFETY: the path ends with a zero.
        let code = unsafe { MsiOpenDatabaseW(letters.as_ptr(), how, &mut database) };
        match code {
            0 => Ok(Database(Handle(database))),
            code => Err(format!(
                "reading the tables of {path}: {}{}",
                said(code),
                last_error()
            )),
        }
    }

    /// Makes the changes of the transform `name`. One that is for another package of the same
    /// product may add what is there and change what is not, which the service lets pass as well.
    pub fn transform(&self, name: &str) -> Result<()> {
        const LET_PASS: i32 = 0x1 | 0x2 | 0x4 | 0x8 | 0x10 | 0x20;
        let letters = wide(name);
        // SAFETY: the name ends with a zero.
        let code = unsafe { MsiDatabaseApplyTransformW(self.0 .0, letters.as_ptr(), LET_PASS) };
        check(code, || format!("changing the package by {name}"))
    }

    pub fn commit(&self) -> Result<()> {
        // SAFETY: the database is open.
        let code = unsafe { MsiDatabaseCommit(self.0 .0) };
        check(code, || "writing the changed package".into())
    }

    /// The records `query` gives for `parameters`, which stand for its question marks.
    pub fn select(&self, query: &str, parameters: &[&str]) -> Result<Vec<Record>> {
        let failed = || format!("asking the package {query:?}");
        let letters = wide(query);
        let parameters = Record::of(parameters);
        let mut view = 0;
        // SAFETY: the query ends with a zero, and every handle is open.
        unsafe {
            check(
                MsiDatabaseOpenViewW(self.0 .0, letters.as_ptr(), &mut view),
                failed,
            )?;
            let view = Handle(view);
            check(MsiViewExecute(view.0, parameters.0 .0), failed)?;
            let mut found = Vec::new();
            loop {
                let mut record = 0;
                match MsiViewFetch(view.0, &mut record) {
                    ERROR_NO_MORE_ITEMS => return Ok(found),
                    code => check(code, failed)?,
                }
                found.push(Record(Handle(record)));
            }
        }
    }

    /// `columns` of every record of `table`; none when the package has no such table.
    pub fn table(&self, table: &str, columns: &str) -> Result<Vec<Record>> {
        if !self.has(table)? {
            return Ok(Vec::new());
        }
        let columns: Vec<String> = columns
            .split_whitespace()
            .map(|name| format!("`{name}`"))
            .collect();
        self.select(&format!("SELECT {} FROM `{table}`", columns.join(",")), &[])
    }

    pub fn has(&self, table: &str) -> Result<bool> {
        let query = "SELECT `Name` FROM `_Tables` WHERE `Name`=?";
        Ok(!self.select(query, &[table])?.is_empty())
    }
}

/// A property of a product; empty when it has none of this name.
pub fn property_of(session: MSIHANDLE, name: &str) -> String {
    let name = wide(name);
    // SAFETY: the name ends with a zero, and the room is as long as said.
    read_text(|room, length| unsafe { MsiGetPropertyW(session, name.as_ptr(), room, length) })
        .unwrap_or_default()
}

/// A package, as a product that would be installed.
pub struct Session(Handle);

impl Session {
    /// COM must be ready on this thread.
    ///
    /// The library is given the package's tables, opened here, where it cannot open the file as a
    /// product's by itself. What each way failed with is said.
    pub fn open(package: &str) -> Result<Session> {
        // SAFETY: no window is named.
        unsafe { MsiSetInternalUI(INSTALLUILEVEL_NONE, null_mut()) };
        let by_itself = match Session::of(package) {
            Ok(session) => return Ok(session),
            Err(why) => why,
        };
        eprintln!("opening the package {package}: {by_itself}");
        let file = match std::fs::File::open(package) {
            Ok(_) => "its file can be read".to_owned(),
            Err(why) => format!("its file cannot be read: {why}"),
        };
        let database = Database::open(package).map_err(|why| format!("{why}; {file}"))?;
        let session = Session::of(&format!("#{}", database.0 .0))
            .map_err(|why| format!("opening the tables of {package} as a product: {why}"))?;
        // The library knows no file, so no folder that its files are beside.
        let folder = std::path::Path::new(package).parent();
        let folder = folder.map(|folder| folder.join("").to_string_lossy().into_owned());
        session.set("SourceDir", &folder.unwrap_or_default());
        Ok(session)
    }

    fn of(named: &str) -> Result<Session> {
        let named = wide(named);
        let mut session = 0;
        // SAFETY: the text ends with a zero.
        let code = unsafe { MsiOpenPackageExW(named.as_ptr(), IGNORE_MACHINE_STATE, &mut session) };
        match code {
            0 => Ok(Session(Handle(session))),
            code => Err(format!("{}{}", said(code), last_error())),
        }
    }

    pub fn handle(&self) -> MSIHANDLE {
        self.0 .0
    }

    pub fn database(&self) -> Database {
        // SAFETY: the session is open.
        Database(Handle(unsafe { MsiGetActiveDatabase(self.0 .0) }))
    }

    /// Has the library do one of the actions it does without its service.
    pub fn act(&self, action: &str) -> Result<()> {
        let name = wide(action);
        // SAFETY: the name ends with a zero.
        let code = unsafe { MsiDoActionW(self.0 .0, name.as_ptr()) };
        check(code, || format!("the package's action {action}"))
    }

    pub fn property(&self, name: &str) -> String {
        property_of(self.0 .0, name)
    }

    /// An empty text takes the property away. The library keeps some to itself, which stay.
    pub fn set(&self, name: &str, value: &str) {
        let (name, value) = (wide(name), wide(value));
        // SAFETY: both texts end with a zero.
        unsafe { MsiSetPropertyW(self.0 .0, name.as_ptr(), value.as_ptr()) };
    }

    /// Whether `condition` holds. None at all does.
    pub fn holds(&self, condition: &str) -> Result<bool> {
        let letters = wide(condition);
        // SAFETY: the text ends with a zero.
        match unsafe { MsiEvaluateConditionW(self.0 .0, letters.as_ptr()) } {
            ERROR => Err(format!(
                "the package has a condition of no sense: {condition}"
            )),
            answer => Ok(answer != FALSE),
        }
    }

    /// `text` with what stands for properties, folders and files in it.
    pub fn format(&self, text: &str) -> Result<String> {
        if !text.contains(['[', '{']) {
            return Ok(text.to_owned());
        }
        let record = Record::new(1);
        record.set(0, text);
        // SAFETY: the room is as long as said.
        read_text(|room, length| unsafe { MsiFormatRecordW(self.0 .0, record.0 .0, room, length) })
            .map_err(|code| format!("reading {text:?} of the package: {}", said(code)))
    }

    /// Where the package puts its folder `directory`, with a backslash at the end.
    pub fn target(&self, directory: &str) -> Result<String> {
        self.folder(directory, MsiGetTargetPathW)
    }

    /// Where the files of the folder `directory` are that lie beside the package.
    pub fn source(&self, directory: &str) -> Result<String> {
        self.folder(directory, MsiGetSourcePathW)
    }

    fn folder(
        &self,
        directory: &str,
        ask: unsafe extern "system" fn(MSIHANDLE, PCWSTR, *mut u16, *mut u32) -> u32,
    ) -> Result<String> {
        let name = wide(directory);
        // SAFETY: the name ends with a zero, and the room is as long as said.
        read_text(|room, length| unsafe { ask(self.0 .0, name.as_ptr(), room, length) })
            .map_err(|code| format!("finding the package's folder {directory}: {}", said(code)))
    }

    /// Whether the part `component` of the product is among what is installed.
    pub fn installs(&self, component: &str) -> bool {
        let name = wide(component);
        let (mut before, mut after) = (INSTALLSTATE_UNKNOWN, INSTALLSTATE_UNKNOWN);
        // SAFETY: the name ends with a zero.
        let code =
            unsafe { MsiGetComponentStateW(self.0 .0, name.as_ptr(), &mut before, &mut after) };
        code == 0 && [INSTALLSTATE_LOCAL, INSTALLSTATE_SOURCE].contains(&after)
    }

    /// Works out the folders and what is installed: what the package gives for the level it asks
    /// for, and the features it or its actions name.
    pub fn cost(&self) -> Result<()> {
        for action in ["CostInitialize", "FileCost", "CostFinalize"] {
            self.act(action)?;
        }
        self.choose()
    }

    /// Chooses what is installed as the service does without a user's choice.
    pub fn choose(&self) -> Result<()> {
        let level = self.property("INSTALLLEVEL").parse().unwrap_or(1);
        // SAFETY: the call takes a number.
        let code = unsafe { MsiSetInstallLevel(self.0 .0, level) };
        check(code, || "choosing what is installed".into())?;
        for (feature, state) in self.chosen()? {
            let name = wide(&feature);
            // SAFETY: the name ends with a zero.
            let code = unsafe { MsiSetFeatureStateW(self.0 .0, name.as_ptr(), state) };
            check(code, || format!("choosing the feature {feature}"))?;
        }
        Ok(())
    }

    /// The features that are named for it, or against it, and how each is to be.
    pub fn chosen(&self) -> Result<Vec<(String, INSTALLSTATE)>> {
        let features = self.database().table("Feature", "Feature")?;
        let mut chosen = Vec::new();
        for (property, state) in [
            ("ADDLOCAL", INSTALLSTATE_LOCAL),
            ("ADDDEFAULT", INSTALLSTATE_DEFAULT),
            ("REMOVE", INSTALLSTATE_ABSENT),
        ] {
            let named = self.property(property);
            for feature in &features {
                let feature = feature.text(1);
                if named == "ALL" || named.split(',').any(|name| name == feature) {
                    chosen.push((feature, state));
                }
            }
        }
        Ok(chosen)
    }

    /// Every property.
    pub fn properties(&self) -> Result<Vec<(String, String)>> {
        let found = (self.database()).select("SELECT `Property`,`Value` FROM `_Property`", &[])?;
        Ok(found.iter().map(|one| (one.text(1), one.text(2))).collect())
    }

    /// How the package has its files, by the marks of its summary: 1 when those beside it have
    /// their short names, 2 when they are packed.
    pub fn kind_of_source(&self) -> i32 {
        const WORD_COUNT: u32 = 15;
        let database = self.database();
        let (mut information, mut kind, mut number, mut length) = (0, 0, 0, 0);
        // SAFETY: the database is open, and no text is asked for.
        unsafe {
            if MsiGetSummaryInformationW(database.0 .0, null(), 0, &mut information) != 0 {
                return 0;
            }
            let information = Handle(information);
            MsiSummaryInfoGetPropertyW(
                information.0,
                WORD_COUNT,
                &mut kind,
                &mut number,
                null_mut(),
                null_mut(),
                &mut length,
            );
        }
        number
    }
}
