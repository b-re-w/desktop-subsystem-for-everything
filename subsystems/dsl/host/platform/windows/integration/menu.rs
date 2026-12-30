//! The guest's apps in Windows' start menu: a shortcut for each in the user's Programs folder,
//! with an icon file of its own and the AppUserModelID its windows have. An app that opens files
//! or links is also in "Open with" and among the choices of Windows' default apps; it is never
//! made the default, which is the user's to say.

use std::path::{Path, PathBuf};

use dsx_base::background_process::command_line;
use dsx_base::com_apartment::ComApartment;
use dsx_base::user_folders::{own_folder, UserFolder};
use dsx_window::shell_link::{self, Shortcut};
use windows_sys::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS};
use windows_sys::Win32::System::Registry::{
    RegCloseKey, RegCreateKeyExW, RegDeleteKeyValueW, RegDeleteTreeW, RegOpenKeyExW,
    RegSetValueExW, HKEY, HKEY_CURRENT_USER, KEY_READ, KEY_WRITE, REG_OPTION_NON_VOLATILE, REG_SZ,
};
use windows_sys::Win32::UI::Shell::{SHChangeNotify, SHCNE_ASSOCCHANGED, SHCNF_IDLIST};

use super::{Shell, Shown};
use crate::integration::icons;
use crate::layout;

/// Where Windows keeps what opens which files.
const CLASSES: &str = r"Software\Classes";
/// Where Windows finds the apps that can be the default for something.
const REGISTERED: &str = r"Software\RegisteredApplications";
/// Where DSL says what each app opens.
const OWN: &str = r"Software\DSL\Apps";

/// The kinds of file and link an app opens are at most this many in the registry.
const MAX_TYPES: usize = 512;

pub struct Host {
    programs: PathBuf,
    /// Each app's icon, in a folder of the app's.
    icons: PathBuf,
}

/// The kernel's process reads no icon here: it is told of each ([`mixer_icon`]).
pub fn sound_icons(_state: &Path) -> Option<PathBuf> {
    None
}

/// The icon of the app `package` as Windows' volume mixer takes it: the file and the icon's number
/// in it. `None` when the app has none.
pub fn mixer_icon(state: &Path, package: &str) -> Option<String> {
    icon_file(state, package).map(|file| format!("{},0", file.display()))
}

fn icon_file(state: &Path, package: &str) -> Option<PathBuf> {
    // The folder holds the one file `write_icon()` leaves there.
    std::fs::read_dir(icons_folder(state).join(package))
        .ok()?
        .flatten()
        .map(|entry| entry.path())
        .find(|path| path.extension().is_some_and(|kind| kind == "ico"))
}

/// An app's icon as a program of Windows can have it, of at most `most` bytes: the largest picture, and the
/// largest of those that are no larger than `small` pixels. One that there is none of is empty.
pub fn icon_pngs(
    state: &Path,
    distribution: &str,
    app: &str,
    most: usize,
    small: u32,
) -> (Vec<u8>, Vec<u8>) {
    let package = dsl_integration_protocol::desktop_id(distribution, app);
    let own = package.strip_prefix(dsl_integration_protocol::DESKTOP_PREFIX);
    let file = own.and_then(|own| std::fs::read(icon_file(state, own)?).ok());
    let images = file.and_then(|file| dsx_exe_resources::parse_ico(&file).ok());
    let mut pictures: Vec<(u32, Vec<u8>)> = (images.into_iter().flatten())
        .map(|image| image.data)
        .filter(|png| png.len() <= most && dsx_exe_resources::png_icon(png).is_some())
        .filter_map(|png| Some((dsx_base::png::size(&png)?.0, png)))
        .collect();
    pictures.sort_by_key(|(size, _)| *size);
    let is_small = |(size, _): &&(u32, Vec<u8>)| *size <= small;
    let small = pictures.iter().rev().find(is_small);
    let small = small.map(|(_, png)| png.clone()).unwrap_or_default();
    let large = pictures.pop().map(|(_, png)| png).unwrap_or_default();
    (large, small)
}

/// The apps' icons: a folder for each app, by the name the mixer knows it by.
fn icons_folder(state: &Path) -> PathBuf {
    layout::apps(state).join("icons")
}

impl Host {
    pub fn new(state: &Path) -> Result<Host, String> {
        let roaming = own_folder(UserFolder::RoamingAppData)?;
        Ok(Host {
            programs: roaming.join(r"Microsoft\Windows\Start Menu\Programs"),
            icons: icons_folder(state),
        })
    }

    fn shortcut(&self, file: &str) -> PathBuf {
        self.programs.join(format!("{file}.lnk"))
    }

    /// The folder of the app's icon, by the name the mixer looks it up with.
    fn icon_folder(&self, id: &str) -> PathBuf {
        let name = id.strip_prefix(dsl_integration_protocol::DESKTOP_PREFIX);
        self.icons.join(name.unwrap_or(id))
    }

    /// Writes the app's icon and gives its place. Each image has a file name of its own: the
    /// shell keeps what it once read under a name.
    fn write_icon(&self, shown: &Shown<'_>) -> Result<Option<PathBuf>, String> {
        let folder = self.icon_folder(&shown.id);
        let Some(bytes) = icons::windows(&shown.app.icons) else {
            let _ = std::fs::remove_dir_all(folder);
            return Ok(None);
        };
        let name = format!("{:016x}.ico", dsx_base::number::number(&bytes));
        let path = folder.join(&name);
        dsx_files::file_write::replace_in_new_folder(&path, &bytes, "new")
            .map_err(|why| format!("{}: {why}", path.display()))?;
        for old in std::fs::read_dir(&folder).into_iter().flatten().flatten() {
            if old.file_name().to_string_lossy() != name.as_str() {
                let _ = std::fs::remove_file(old.path());
            }
        }
        Ok(Some(path))
    }
}

impl Shell for Host {
    fn write(&mut self, shown: &Shown<'_>) -> Result<(), String> {
        let _com = ComApartment::enter();
        let icon = self.write_icon(shown)?;
        // An app without one has the opener's.
        let icon = icon.as_deref().unwrap_or(shown.opener);
        let shortcut = Shortcut {
            target: shown.opener.to_owned(),
            arguments: arguments(&shown.arguments()),
            icon: (icon.to_owned(), 0),
            working_dir: shown.opener.parent().unwrap_or(Path::new("")).to_owned(),
            description: shown.comment.chars().take(250).collect(),
            app_user_model_id: shown.id.clone(),
        };
        shell_link::write(&self.shortcut(&shown.file), &shortcut)?;
        unregister(&shown.id)?;
        for (key, name, value) in registered(shown, icon) {
            set(&key, &name, &value)?;
        }
        Ok(())
    }

    fn remove(&mut self, id: &str, file: &str) -> Result<(), String> {
        let _ = std::fs::remove_dir_all(self.icon_folder(id));
        unregister(id)?;
        match std::fs::remove_file(self.shortcut(file)) {
            Err(why) if why.kind() != std::io::ErrorKind::NotFound => Err(why.to_string()),
            _ => Ok(()),
        }
    }

    fn exists(&self, file: &str) -> bool {
        self.shortcut(file).is_file()
    }

    fn is_taken(&self, file: &str, id: &str) -> bool {
        if !self.exists(file) {
            return false;
        }
        let _com = ComApartment::enter();
        shell_link::read(&self.shortcut(file)).map_or(true, |known| known.app_user_model_id != id)
    }

    fn changed(&mut self) {
        // The shell watches the Programs folder itself; of the kinds of files it is told.
        // SAFETY: the event takes no items.
        unsafe {
            SHChangeNotify(
                SHCNE_ASSOCCHANGED as i32,
                SHCNF_IDLIST,
                std::ptr::null(),
                std::ptr::null(),
            )
        };
    }
}

/// `arguments` as the part of a command line after the program.
fn arguments(arguments: &[String]) -> String {
    let line = command_line("x", arguments);
    let program = command_line("x", &[]);
    line[program.len()..].trim_start().to_owned()
}

/// The registry values that say what the app opens: the key, the name and the text. None for an
/// app that opens nothing.
fn registered(shown: &Shown<'_>, icon: &Path) -> Vec<(String, String, String)> {
    let id = &shown.id;
    let mut extensions: Vec<String> = (shown.app.file_types.iter())
        .flat_map(|file| &file.extensions)
        .filter(|ending| is_ending(ending))
        .map(|ending| format!(".{}", ending.to_lowercase()))
        .collect();
    extensions.sort();
    extensions.dedup();
    extensions.truncate(MAX_TYPES);
    let schemes: Vec<&String> = (shown.app.url_schemes.iter())
        .filter(|scheme| is_scheme(scheme))
        .take(MAX_TYPES)
        .collect();
    if extensions.is_empty() && schemes.is_empty() {
        return Vec::new();
    }
    // The shell puts the file or the link where `%1` is, as it is: one with spaces needs quotes.
    let command = command_line(&shown.opener.to_string_lossy(), &shown.arguments()) + " \"%1\"";
    let class = format!(r"{CLASSES}\{id}");
    let abilities = format!(r"{OWN}\{id}\Capabilities");
    let mut values: Vec<(String, String, String)> = Vec::new();
    let mut add = |key: String, name: &str, value: &str| {
        values.push((key, name.to_owned(), value.to_owned()));
    };
    add(class.clone(), "", &shown.label);
    add(class.clone(), "AppUserModelID", id);
    add(
        format!(r"{class}\DefaultIcon"),
        "",
        &format!("{},0", icon.display()),
    );
    add(format!(r"{class}\shell\open\command"), "", &command);
    let application = format!(r"{class}\Application");
    add(application.clone(), "ApplicationName", &shown.label);
    add(
        application,
        "ApplicationIcon",
        &format!("{},0", icon.display()),
    );
    add(abilities.clone(), "ApplicationName", &shown.label);
    // Windows lists no app that does not describe itself.
    let described = if shown.comment.is_empty() {
        &shown.label
    } else {
        &shown.comment
    };
    add(abilities.clone(), "ApplicationDescription", described);
    for extension in &extensions {
        add(format!(r"{CLASSES}\{extension}\OpenWithProgids"), id, "");
        add(format!(r"{abilities}\FileAssociations"), extension, id);
    }
    if !schemes.is_empty() {
        add(class, "URL Protocol", "");
    }
    for scheme in schemes {
        add(format!(r"{abilities}\UrlAssociations"), scheme, id);
    }
    add(REGISTERED.to_owned(), id, &abilities);
    values
}

fn is_ending(ending: &str) -> bool {
    (1..=32).contains(&ending.len())
        && !ending.starts_with('.')
        && ending
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"-_+.".contains(&byte))
}

fn is_scheme(scheme: &str) -> bool {
    scheme.len() > 1
        && scheme.starts_with(|c: char| c.is_ascii_alphabetic())
        && scheme
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"+-.".contains(&byte))
}

/// Takes back everything [`registered`] says, by what the app's own key says of it.
fn unregister(id: &str) -> Result<(), String> {
    let own = format!(r"{OWN}\{id}");
    let abilities = format!(r"{own}\Capabilities");
    for extension in names(&format!(r"{abilities}\FileAssociations"))? {
        delete_value(&format!(r"{CLASSES}\{extension}\OpenWithProgids"), id)?;
    }
    delete_value(REGISTERED, id)?;
    delete_tree(&format!(r"{CLASSES}\{id}"))?;
    delete_tree(&own)
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

fn done(status: u32, what: &str) -> Result<(), String> {
    match status {
        ERROR_SUCCESS | ERROR_FILE_NOT_FOUND => Ok(()),
        status => Err(format!(
            "the registry's {what}: {}",
            std::io::Error::from_raw_os_error(status as i32)
        )),
    }
}

/// An open key of the user's.
struct Key(HKEY);

impl Drop for Key {
    fn drop(&mut self) {
        // SAFETY: open, and closed once.
        unsafe { RegCloseKey(self.0) };
    }
}

fn set(key: &str, name: &str, value: &str) -> Result<(), String> {
    let mut open: HKEY = std::ptr::null_mut();
    let (path, value) = (wide(key), wide(value));
    // SAFETY: NUL-terminated text and an out pointer.
    let status = unsafe {
        RegCreateKeyExW(
            HKEY_CURRENT_USER,
            path.as_ptr(),
            0,
            std::ptr::null(),
            REG_OPTION_NON_VOLATILE,
            KEY_WRITE,
            std::ptr::null(),
            &mut open,
            std::ptr::null_mut(),
        )
    };
    done(status, key)?;
    let open = Key(open);
    // SAFETY: an open key, NUL-terminated text, and the size of the value in bytes.
    let status = unsafe {
        RegSetValueExW(
            open.0,
            wide(name).as_ptr(),
            0,
            REG_SZ,
            value.as_ptr().cast(),
            (value.len() * 2) as u32,
        )
    };
    done(status, key)
}

/// The names of the values of `key`; none when it is not there.
fn names(key: &str) -> Result<Vec<String>, String> {
    use windows_sys::Win32::System::Registry::RegEnumValueW;
    let mut open: HKEY = std::ptr::null_mut();
    // SAFETY: NUL-terminated text and an out pointer.
    let status = unsafe {
        RegOpenKeyExW(
            HKEY_CURRENT_USER,
            wide(key).as_ptr(),
            0,
            KEY_READ,
            &mut open,
        )
    };
    if status == ERROR_FILE_NOT_FOUND {
        return Ok(Vec::new());
    }
    done(status, key)?;
    let open = Key(open);
    let mut names = Vec::new();
    loop {
        let mut name = [0u16; 256];
        let mut length = name.len() as u32;
        // SAFETY: an open key and a buffer of the length given.
        let status = unsafe {
            RegEnumValueW(
                open.0,
                names.len() as u32,
                name.as_mut_ptr(),
                &mut length,
                std::ptr::null(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            )
        };
        if status != ERROR_SUCCESS {
            return Ok(names);
        }
        names.push(String::from_utf16_lossy(&name[..length as usize]));
    }
}

fn delete_value(key: &str, name: &str) -> Result<(), String> {
    // SAFETY: NUL-terminated text.
    let status =
        unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, wide(key).as_ptr(), wide(name).as_ptr()) };
    done(status, key)
}

fn delete_tree(key: &str) -> Result<(), String> {
    // SAFETY: NUL-terminated text.
    let status = unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, wide(key).as_ptr()) };
    done(status, key)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::integration::menu::Names;
    use dsl_integration_protocol::{App, FileType};

    fn shown<'a>(app: &'a App, names: &'a Names) -> Shown<'a> {
        Shown {
            id: "dsl.ubuntu.org.x.Edit".into(),
            file: "Edit".into(),
            distribution: "ubuntu",
            app,
            label: "Edit".into(),
            comment: String::new(),
            names,
            opener: Path::new(r"C:\Program Files\DSL\dsl-open.exe"),
            state: None,
        }
    }

    const NAMES: Names = Names {
        distribution: None,
        sandbox: false,
    };

    #[test]
    fn lfr5_an_app_that_opens_files_is_offered_and_never_the_default() {
        let app = App {
            id: "org.x.Edit.desktop".into(),
            file_types: vec![FileType {
                mime: "text/plain".into(),
                extensions: vec!["TXT".into(), r"a\b".into()],
            }],
            url_schemes: vec!["mailto".into(), "c".into()],
            ..App::default()
        };
        let values = registered(&shown(&app, &NAMES), Path::new(r"C:\x.ico"));
        let value = |key: &str, name: &str| {
            values
                .iter()
                .find(|(known, known_name, _)| known == key && known_name == name)
                .map(|(_, _, value)| value.as_str())
        };
        let id = "dsl.ubuntu.org.x.Edit";
        assert_eq!(
            value(
                r"Software\Classes\dsl.ubuntu.org.x.Edit\shell\open\command",
                ""
            ),
            Some(r#""C:\Program Files\DSL\dsl-open.exe" ubuntu org.x.Edit.desktop "%1""#)
        );
        assert_eq!(
            value(r"Software\Classes\.txt\OpenWithProgids", id),
            Some("")
        );
        assert!(value(r"Software\Classes\.txt", "").is_none());
        let abilities = r"Software\DSL\Apps\dsl.ubuntu.org.x.Edit\Capabilities";
        assert_eq!(value(REGISTERED, id), Some(abilities));
        let schemes = format!(r"{abilities}\UrlAssociations");
        assert_eq!(value(&schemes, "mailto"), Some(id));
        assert_eq!(value(&schemes, "c"), None);
        assert!(!values.iter().any(|(key, ..)| key.contains(r"a\b")));
    }

    #[test]
    fn l_fr28_an_apps_programs_have_the_largest_picture_and_one_for_a_row_of_a_list() {
        let state = std::env::temp_dir().join(format!("dsl-icon-pngs-{}", std::process::id()));
        let folder = icons_folder(&state).join("ubuntu.org.x.Edit");
        std::fs::create_dir_all(&folder).unwrap();
        let picture = |side: u32| {
            let image = dsx_base::png::Rgba {
                width: side,
                height: side,
                pixels: [1, 2, 3, 255].repeat((side * side) as usize),
            };
            dsx_base::png::encode(&image, true)
        };
        let of = |app: &str| icon_pngs(&state, "ubuntu", app, 1 << 20, 48);
        assert_eq!(of("org.x.Edit.desktop"), (Vec::new(), Vec::new()));
        let all = [48, 256, 16].map(picture);
        let all: Vec<&[u8]> = all.iter().map(Vec::as_slice).collect();
        let file = dsx_base::icon_files::ico(&all).unwrap();
        std::fs::write(folder.join("0123456789abcdef.ico"), file).unwrap();
        assert_eq!(of("org.x.Edit.desktop"), (picture(256), picture(48)));
        std::fs::remove_dir_all(&state).unwrap();
    }

    #[test]
    fn x_fr12_the_mixer_is_told_where_an_apps_icon_is() {
        let state = std::env::temp_dir().join(format!("dsl-mixer-icon-{}", std::process::id()));
        let folder = icons_folder(&state).join("ubuntu.org.x.Edit");
        std::fs::create_dir_all(&folder).unwrap();
        assert_eq!(mixer_icon(&state, "ubuntu.org.x.Edit"), None);
        let file = folder.join("0123456789abcdef.ico");
        std::fs::write(&file, b"an icon").unwrap();
        let told = mixer_icon(&state, "ubuntu.org.x.Edit");
        assert_eq!(told, Some(format!("{},0", file.display())));
        assert_eq!(mixer_icon(&state, "ubuntu.org.x.Other"), None);
        std::fs::remove_dir_all(&state).unwrap();
    }

    #[test]
    fn lfr5_an_app_that_opens_nothing_leaves_the_registry_alone() {
        let app = App::default();
        assert!(registered(&shown(&app, &NAMES), Path::new("x")).is_empty());
    }

    #[test]
    fn lfr5_the_shortcuts_arguments_are_one_each() {
        let given = ["--state", r"D:\my state", "ubuntu", "x.desktop"].map(str::to_owned);
        assert_eq!(
            arguments(&given),
            r#"--state "D:\my state" ubuntu x.desktop"#
        );
    }
}
