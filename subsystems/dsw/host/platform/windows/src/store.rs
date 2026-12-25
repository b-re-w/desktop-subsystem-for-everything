//! The files of an app, and what is written down of each app.
//!
//! What is written down is in a folder no container is let into: an app cannot give itself what
//! the user did not allow.

use std::fs;
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};

use dsw_host_core::app::{Id, Program};
use dsw_view::files::Place;
use dsw_view::paths::{below, join, same};
use dsw_view::told::Told;
use dsx_base::com_apartment::ComApartment;
use dsx_base::user_folders::{own_folder, UserFolder};
use dsx_window::shell_link;
use windows_sys::core::GUID;
use windows_sys::Win32::Storage::FileSystem::{
    GetLogicalDrives, GetShortPathNameW, QueryDosDeviceW, ReplaceFileW,
};
use windows_sys::Win32::System::Com::CoTaskMemFree;
use windows_sys::Win32::UI::Shell::{
    FOLDERID_ProgramData, FOLDERID_ProgramFiles, FOLDERID_ProgramFilesX86, FOLDERID_PublicDesktop,
    FOLDERID_Windows, SHGetKnownFolderPath,
};

use crate::offered::Folder;
use crate::{failed, wide};

/// A folder of the host's.
fn known(folder: &GUID) -> Result<String, String> {
    let mut path = null_mut();
    // SAFETY: what is returned is freed whatever the answer is, as the host asks.
    unsafe {
        let found = SHGetKnownFolderPath(folder, 0, null_mut(), &mut path);
        let text = (found >= 0).then(|| {
            let length = (0..).take_while(|at| *path.add(*at) != 0).count();
            String::from_utf16_lossy(std::slice::from_raw_parts(path, length))
        });
        CoTaskMemFree(path.cast());
        text.ok_or_else(|| {
            let why = std::io::Error::from_raw_os_error(found);
            format!("finding a folder of the system: {why}")
        })
    }
}

fn users(folder: UserFolder) -> Result<String, String> {
    Ok(own_folder(folder)?.to_string_lossy().into_owned())
}

/// The folders of the host that matter to an app, by the paths they have outside and inside.
pub struct Folders {
    pub system: String,
    programs: [String; 2],
    all_users: String,
    public_desktop: String,
    local: String,
    roaming: String,
    downloads: String,
    /// The user's own folders.
    own: Vec<String>,
}

const START_MENU: &str = r"Microsoft\Windows\Start Menu\Programs";

impl Folders {
    pub fn find() -> Result<Folders, String> {
        let own = [
            UserFolder::Profile,
            UserFolder::Desktop,
            UserFolder::Documents,
            UserFolder::Music,
            UserFolder::Pictures,
            UserFolder::Videos,
        ];
        Ok(Folders {
            system: known(&FOLDERID_Windows)?,
            programs: [
                known(&FOLDERID_ProgramFiles)?,
                known(&FOLDERID_ProgramFilesX86)?,
            ],
            all_users: known(&FOLDERID_ProgramData)?,
            public_desktop: known(&FOLDERID_PublicDesktop)?,
            local: users(UserFolder::LocalAppData)?,
            roaming: users(UserFolder::RoamingAppData)?,
            downloads: users(UserFolder::Downloads)?,
            own: own.into_iter().map(users).collect::<Result<_, _>>()?,
        })
    }

    /// Those of the system, of programs and of what programs keep.
    pub fn of_the_system(&self) -> Vec<String> {
        let [programs, narrow] = &self.programs;
        [
            &self.system,
            programs,
            narrow,
            &self.all_users,
            &self.local,
            &self.roaming,
        ]
        .map(String::clone)
        .into()
    }

    /// Where shortcuts to programs are: the start menus and the desktops.
    fn of_shortcuts(&self) -> [String; 4] {
        [
            join(&self.all_users, START_MENU),
            join(&self.roaming, START_MENU),
            self.public_desktop.clone(),
            // The second of the user's own folders.
            self.own[1].clone(),
        ]
    }

    /// The folders every app finds on its drives, as on a computer nothing is installed on.
    fn first(&self) -> Vec<String> {
        let mut all = self.of_the_system();
        all.extend(
            self.programs
                .iter()
                .map(|folder| join(folder, "Common Files")),
        );
        all.push(join(&self.local, "Temp"));
        all.push(self.downloads.clone());
        all.extend(self.own.iter().cloned());
        all.extend(self.of_shortcuts());
        all
    }
}

/// The drives of the host with the kernel's names for them. Those of the network have none a file
/// could be found by.
pub fn drives() -> Vec<(char, String)> {
    // SAFETY: the call takes nothing.
    let letters = unsafe { GetLogicalDrives() };
    (0..26u8)
        .filter(|at| letters & 1 << at != 0)
        .filter_map(|at| {
            let drive = char::from(b'A' + at);
            let name = wide(&format!("{drive}:"));
            let mut room = [0u16; 512];
            // SAFETY: the name ends with a zero, and the room is as long as said.
            let length =
                unsafe { QueryDosDeviceW(name.as_ptr(), room.as_mut_ptr(), room.len() as u32) };
            let end = room.iter().position(|letter| *letter == 0)?;
            let device = String::from_utf16(&room[..end]).ok()?;
            (length != 0 && device.starts_with(r"\Device\") && !device.contains(';'))
                .then_some((drive, device))
        })
        .collect()
}

/// Where a file the app calls `path` is on the host.
fn own_path(told: &Told, path: &str) -> Option<PathBuf> {
    match told.file(path, false) {
        Place::Own(own) | Place::System(own) => Some(PathBuf::from(own)),
        Place::Host | Place::Offered => None,
    }
}

fn make_folder(path: &Path) -> Result<(), String> {
    fs::create_dir_all(path).map_err(|why| format!("making {}: {why}", path.display()))
}

/// Makes the folders every app starts with.
pub fn make(told: &Told, folders: &Folders) -> Result<(), String> {
    for folder in folders.first() {
        if let Some(own) = own_path(told, &folder) {
            make_folder(&own)?;
        }
    }
    Ok(())
}

/// The host's folder of all containers, which no app may change, and the path of this one's below
/// it. What this program does in an app's folder it does from there, so that no link the app put on
/// the way leads it out.
pub fn container_folder(told: &Told) -> Result<(Folder, &str), String> {
    let mut parts = told.profile.rmatch_indices('\\');
    let end = parts.nth(1).map_or(0, |(at, _)| at);
    Ok((
        Folder::open(&told.profile[..end])?,
        &told.profile[end + 1..],
    ))
}

/// Makes the folders above those the user opened, so that the app finds its way to them. The app may
/// have run before and put a link in the way: this program follows none, since it may write where
/// the app may not. Gives the paths of short names these folders have ([`Told::short_names`]).
pub fn show_offered(told: &Told) -> Result<Vec<(String, String)>, String> {
    let hidden = Told {
        folders: Vec::new(),
        ..told.clone()
    };
    let (all, own_folder) = container_folder(told)?;
    let mut short_names = Vec::new();
    for (folder, _) in &told.folders {
        let Some(own) = own_path(&hidden, folder) else {
            continue;
        };
        let own = own.to_string_lossy();
        let Some(rest) = below(&own, &told.profile) else {
            continue;
        };
        all.make_all(&join(own_folder, rest))?;
        // The drive and the names below it are the last ones of the path.
        let count = folder.trim_end_matches('\\').matches('\\').count();
        let short = short_path(&own)?;
        let names: Vec<&str> = short.rsplitn(count + 1, '\\').take(count).collect();
        let drive = folder.split('\\').take(1);
        let path: Vec<&str> = drive.chain(names.into_iter().rev()).collect();
        let path = path.join(r"\");
        if !same(&path, folder.trim_end_matches('\\')) {
            short_names.push((path, folder.trim_end_matches('\\').to_owned()));
        }
    }
    Ok(short_names)
}

/// The path `path` with the short name of each folder that has one.
fn short_path(path: &str) -> Result<String, String> {
    // So that it may be of any length.
    let letters = wide(&format!(r"\\?\{path}"));
    let mut room = vec![0u16; 300];
    loop {
        // SAFETY: the path ends with a zero, and the room is as long as said.
        let length =
            unsafe { GetShortPathNameW(letters.as_ptr(), room.as_mut_ptr(), room.len() as u32) };
        match length as usize {
            0 => return Err(failed(&format!("asking for the short names of {path}"))),
            length if length < room.len() => {
                return Ok(String::from_utf16_lossy(&room[..length]));
            }
            length => room = vec![0; length],
        }
    }
}

/// Copies the installer `file` to where an app finds what the user downloaded.
pub fn bring(told: &Told, folders: &Folders, file: &Path) -> Result<Program, String> {
    let name =
        |part: Option<&std::ffi::OsStr>| part.unwrap_or_default().to_string_lossy().into_owned();
    let path = join(&folders.downloads, &name(file.file_name()));
    let own =
        own_path(told, &path).ok_or_else(|| format!("{path} is not among the app's own files"))?;
    fs::copy(file, &own).map_err(|why| format!("copying {}: {why}", file.display()))?;
    Ok(Program {
        name: name(file.file_stem()),
        path,
        ..Program::default()
    })
}

/// The programs the app's shortcuts start, each once.
pub fn programs(told: &Told, folders: &Folders) -> Result<Vec<Program>, String> {
    let _com = ComApartment::enter();
    // A folder of the app's that is a link leads this program where the app may not look.
    let whole = |path: &Path| fs::canonicalize(path).ok();
    let files = whole(Path::new(&told.files));
    let mut found: Vec<Program> = Vec::new();
    for folder in folders.of_shortcuts() {
        let Some(own) = own_path(told, &folder) else {
            continue;
        };
        let is_inside = |path: PathBuf| files.as_ref().is_some_and(|files| path.starts_with(files));
        if !whole(&own).is_some_and(is_inside) {
            continue;
        }
        let mut waiting = vec![own];
        while let Some(folder) = waiting.pop() {
            let entries = match fs::read_dir(&folder) {
                Ok(entries) => entries,
                Err(why) if why.kind() == ErrorKind::NotFound => continue,
                Err(why) => return Err(format!("reading {}: {why}", folder.display())),
            };
            for entry in entries.flatten() {
                let path = entry.path();
                // A link to a folder is not followed: the app may have made it, and this program
                // may read what the app may not.
                let Ok(kind) = entry.file_type() else {
                    continue;
                };
                if kind.is_dir() {
                    waiting.push(path);
                } else if kind.is_file() && has_ending(&path, "lnk") {
                    if let Some(program) = started_by(told, &path) {
                        if !found.iter().any(|known| {
                            same(&known.path, &program.path) && known.arguments == program.arguments
                        }) {
                            found.push(program);
                        }
                    }
                }
            }
        }
    }
    found.sort_by(|a, b| a.name.cmp(&b.name));
    // The user starts each by its name.
    for at in 1..found.len() {
        let (before, rest) = found.split_at_mut(at);
        let is_taken = |name: &str| before.iter().any(|known| same(&known.name, name));
        let name = rest[0].name.clone();
        rest[0].name = std::iter::once(name.clone())
            .chain((2..).map(|number| format!("{name} {number}")))
            .find(|name| !is_taken(name))
            .unwrap_or(name);
    }
    Ok(found)
}

pub fn has_ending(path: &Path, ending: &str) -> bool {
    path.extension()
        .is_some_and(|found| same(&found.to_string_lossy(), ending))
}

/// The program the shortcut `link` starts; `None` for one to a document or a page.
fn started_by(told: &Told, link: &Path) -> Option<Program> {
    let shortcut = shell_link::read(link).ok()?;
    let path = told.seen(&shortcut.target.to_string_lossy());
    has_ending(Path::new(&path), "exe").then(|| Program {
        name: link
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned(),
        path,
        arguments: shortcut.arguments,
        folder: told.seen(&shortcut.working_dir.to_string_lossy()),
        icon: (
            told.seen(&shortcut.icon.0.to_string_lossy()),
            shortcut.icon.1,
        ),
        window_id: shortcut.app_user_model_id,
    })
}

/// Removes the app's files. They are the app's alone: a link among them is removed, and not what
/// it leads to.
pub fn remove(files: &Path) -> Result<(), String> {
    match fs::remove_dir_all(files) {
        Err(why) if why.kind() != ErrorKind::NotFound => {
            Err(format!("removing {}: {why}", files.display()))
        }
        _ => Ok(()),
    }
}

/// What is written down of each app: a file for each.
pub struct Records(pub PathBuf);

impl Records {
    fn path(&self, id: &Id) -> PathBuf {
        self.0.join(format!("{id}.json"))
    }

    pub fn all(&self) -> Result<Vec<String>, String> {
        let entries = match fs::read_dir(&self.0) {
            Ok(entries) => entries,
            Err(why) if why.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
            Err(why) => return Err(format!("reading {}: {why}", self.0.display())),
        };
        entries
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| has_ending(path, "json"))
            .map(|path| {
                fs::read_to_string(&path)
                    .map_err(|why| format!("reading {}: {why}", path.display()))
            })
            .collect()
    }

    pub fn read(&self, id: &Id) -> Result<Option<String>, String> {
        let path = self.path(id);
        match fs::read_to_string(&path) {
            Ok(text) => Ok(Some(text)),
            Err(why) if why.kind() == ErrorKind::NotFound => Ok(None),
            Err(why) => Err(format!("reading {}: {why}", path.display())),
        }
    }

    pub fn claim(&self, id: &Id, text: &str) -> Result<bool, String> {
        make_folder(&self.0)?;
        let path = self.path(id);
        let failed = |why| format!("writing {}: {why}", path.display());
        match fs::File::create_new(&path) {
            Ok(mut file) => file.write_all(text.as_bytes()).map_err(|why| {
                let _ = fs::remove_file(&path);
                failed(why)
            })?,
            Err(why) if why.kind() == ErrorKind::AlreadyExists => return Ok(false),
            Err(why) => return Err(failed(why)),
        }
        Ok(true)
    }

    /// Written beside it first, so that no half of it is ever read. An app that was removed in the
    /// meantime stays so.
    pub fn keep(&self, id: &Id, text: &str) -> Result<(), String> {
        let path = self.path(id);
        let fresh = path.with_extension("new");
        fs::write(&fresh, text)
            .and_then(|()| {
                let [path, fresh] = [&path, &fresh].map(|path| wide(&path.to_string_lossy()));
                // SAFETY: both paths end with a zero.
                let done = unsafe {
                    ReplaceFileW(path.as_ptr(), fresh.as_ptr(), null(), 0, null(), null())
                };
                if done == 0 {
                    return Err(std::io::Error::last_os_error());
                }
                Ok(())
            })
            .map_err(|why| {
                let _ = fs::remove_file(&fresh);
                format!("writing {}: {why}", path.display())
            })
    }

    /// Forgets the app, and removes the folder when it was the last.
    pub fn forget(&self, id: &Id) -> Result<(), String> {
        let path = self.path(id);
        match fs::remove_file(&path) {
            Err(why) if why.kind() != ErrorKind::NotFound => {
                return Err(format!("removing {}: {why}", path.display()));
            }
            _ => {}
        }
        // The host removes no folder that has something in it.
        for folder in self.0.ancestors().take(2) {
            if fs::remove_dir(folder).is_err() {
                break;
            }
        }
        Ok(())
    }
}
