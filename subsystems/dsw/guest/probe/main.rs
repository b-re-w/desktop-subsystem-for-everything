//! What the tests run in the guest: a program that installs itself as an installer does, and one that
//! tries things and writes down how they went. It is an ordinary app, and knows nothing of DSW.
//!
//! Its name says what it installs: `Probe Setup.exe` a program, `Disk Setup.exe` one that is in a
//! file beside it, `Lasting Setup.exe` one that goes on, `Command Setup.exe` and `Library Setup.exe`
//! the package beside them, and `Driver Setup.exe` a driver. With arguments it does what they say,
//! and writes the answer to [`ANSWER`].

#[cfg(not(windows))]
fn main() {}

#[cfg(windows)]
fn main() {
    std::process::exit(inside::main());
}

#[cfg(windows)]
mod inside {
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::ptr::{null, null_mut};

    use dsx_base::com_apartment::ComApartment;
    use windows::core::{h, Interface, HSTRING};
    use windows::Win32::System::Com::{CoCreateInstance, IPersistFile, CLSCTX_INPROC_SERVER};
    use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};
    use windows_sys::core::w;
    use windows_sys::Win32::Storage::FileSystem::{GetShortPathNameW, GetVolumeInformationW};
    use windows_sys::Win32::System::ApplicationInstallationAndServicing::MsiInstallProductW;
    use windows_sys::Win32::System::Registry::{
        RegCloseKey, RegCreateKeyW, RegEnumKeyExW, RegGetValueW, RegOpenKeyExW, RegSetValueExW,
        HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ, REG_SZ, RRF_RT_REG_SZ,
    };
    use windows_sys::Win32::System::Services::{
        CloseServiceHandle, CreateServiceW, OpenSCManagerW, SC_MANAGER_CREATE_SERVICE,
        SERVICE_ALL_ACCESS, SERVICE_DEMAND_START, SERVICE_ERROR_NORMAL, SERVICE_KERNEL_DRIVER,
    };
    use windows_sys::Win32::System::Threading::{Sleep, INFINITE};
    use windows_sys::Win32::UI::Shell::IsUserAnAdmin;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, GetWindowTextW, SetWindowTextW, WS_OVERLAPPEDWINDOW,
    };

    const ANSWER: &str = r"C:\answer.txt";
    const FOLDER: &str = r"C:\Program Files\DSW Probe";
    const KEY: *const u16 = w!(r"SOFTWARE\DSW Probe");

    pub fn main() -> i32 {
        let own = std::env::current_exe().unwrap_or_default();
        let name = own
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        let arguments: Vec<String> = std::env::args().skip(1).collect();
        let words: Vec<&str> = arguments.iter().map(String::as_str).collect();
        let done = match (name.as_str(), words.as_slice()) {
            ("Probe Setup", []) => install(&own),
            ("Driver Setup", []) => driver(),
            // One that starts what it installed, and ends.
            ("Lasting Setup", []) => install(&own).and_then(|()| {
                let mut app = std::process::Command::new(Path::new(FOLDER).join("probe.exe"));
                let started = app.arg("wait").spawn();
                started
                    .map(drop)
                    .map_err(|why| format!("starting the app: {why}"))
            }),
            // One of several files: the program is beside it.
            ("Disk Setup", []) => match own.with_file_name("probe.bin") {
                program if program.is_file() => install(&program),
                program => Err(format!("{} is missing", program.display())),
            },
            // Those that hand a package beside them to the system's installer: by its command, and
            // by its library.
            ("Command Setup", []) => {
                let package = own.with_file_name("Probe Package.msi");
                let mut installer = std::process::Command::new("msiexec.exe");
                let ended = installer.arg("/i").arg(package).args(["/qn", "GIVEN=be"]);
                match ended.status() {
                    Ok(ended) if ended.success() => Ok(()),
                    ended => Err(format!("the system's installer: {ended:?}")),
                }
            }
            ("Library Setup", []) => {
                let package = HSTRING::from(own.with_file_name("Probe Package.msi").as_path());
                // SAFETY: both texts end with a zero.
                match unsafe { MsiInstallProductW(package.as_ptr(), w!("GIVEN=\"be\"")) } {
                    0 => Ok(()),
                    code => Err(format!("the library of the system's installer: {code}")),
                }
            }
            (_, words) => return answer(words),
        };
        match done {
            Ok(()) => 0,
            Err(why) => {
                // Nothing of an app stays that could not be installed, so the log gets it too.
                eprintln!("{}: {why}", own.display());
                let _ = fs::write(ANSWER, why);
                1
            }
        }
    }

    fn install(own: &Path) -> Result<(), String> {
        let said = |doing: &str, why: std::io::Error| format!("{doing}: {why}");
        // SAFETY: the call takes nothing.
        if unsafe { IsUserAnAdmin() } == 0 {
            return Err("an administrator must install this".into());
        }
        let program = Path::new(FOLDER).join("probe.exe");
        fs::create_dir(FOLDER).map_err(|why| said("making the folder", why))?;
        fs::copy(own, &program).map_err(|why| {
            // Which side of it was refused.
            let read = fs::read(own).map(|bytes| bytes.len());
            let write = fs::write(&program, "");
            format!(
                "copying {} to {}: {why}; reading the one alone: {read:?}; writing the other: \
                 {write:?}",
                own.display(),
                program.display()
            )
        })?;
        fs::write(r"C:\Windows\dsw-probe.ini", "probe").map_err(|why| said("the system", why))?;
        for root in [HKEY_LOCAL_MACHINE, HKEY_CURRENT_USER] {
            write_value(root)?;
        }
        let _com = ComApartment::enter();
        let menu = PathBuf::from(std::env::var("ProgramData").map_err(|why| why.to_string())?)
            .join(r"Microsoft\Windows\Start Menu\Programs\DSW Probe.lnk");
        shortcut(&program, &menu).map_err(|why| format!("making the shortcut: {why}"))
    }

    fn shortcut(program: &Path, menu: &Path) -> windows::core::Result<()> {
        // SAFETY: COM is ready on this thread, and every text ends with a zero.
        unsafe {
            let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
            link.SetPath(&HSTRING::from(program))?;
            link.SetArguments(h!("installed"))?;
            link.SetWorkingDirectory(&HSTRING::from(FOLDER))?;
            link.cast::<IPersistFile>()?
                .Save(&HSTRING::from(menu), true)
        }
    }

    fn write_value(root: HKEY) -> Result<(), String> {
        let value: Vec<u16> = "probe\0".encode_utf16().collect();
        let mut key = null_mut();
        // SAFETY: every text ends with a zero.
        unsafe {
            let made = RegCreateKeyW(root, KEY, &mut key);
            if made != 0 {
                return Err(format!("making the key: {made}"));
            }
            let written = RegSetValueExW(
                key,
                w!("Installed"),
                0,
                REG_SZ,
                value.as_ptr().cast(),
                (value.len() * 2) as u32,
            );
            RegCloseKey(key);
            if written != 0 {
                return Err(format!("writing the value: {written}"));
            }
        }
        Ok(())
    }

    fn has_value(root: HKEY) -> bool {
        let mut value = [0u16; 16];
        let mut size = size_of_val(&value) as u32;
        // SAFETY: every text ends with a zero, and the room is as long as said.
        let read = unsafe {
            RegGetValueW(
                root,
                KEY,
                w!("Installed"),
                RRF_RT_REG_SZ,
                null_mut(),
                value.as_mut_ptr().cast(),
                &mut size,
            )
        };
        read == 0 && String::from_utf16_lossy(&value).starts_with("probe\0")
    }

    /// Has the system install a driver's service, as an installer of one does.
    fn driver() -> Result<(), String> {
        // SAFETY: every text ends with a zero.
        unsafe {
            let manager = OpenSCManagerW(null(), null(), SC_MANAGER_CREATE_SERVICE);
            if manager.is_null() {
                let why = std::io::Error::last_os_error();
                return Err(format!("the list of services: {why}"));
            }
            let service = CreateServiceW(
                manager,
                w!("dsw-probe"),
                w!("DSW Probe"),
                SERVICE_ALL_ACCESS,
                SERVICE_KERNEL_DRIVER,
                SERVICE_DEMAND_START,
                SERVICE_ERROR_NORMAL,
                w!(r"C:\Program Files\DSW Probe\probe.sys"),
                null(),
                null_mut(),
                null(),
                null(),
                null(),
            );
            let made = if service.is_null() {
                let why = std::io::Error::last_os_error();
                Err(format!("making the service: {why}"))
            } else {
                CloseServiceHandle(service);
                Ok(())
            };
            CloseServiceHandle(manager);
            made
        }
    }

    fn answer(words: &[&str]) -> i32 {
        let said = match words {
            ["installed"] => installed(),
            // The same from a program this one starts.
            ["child"] => return start(&Path::new(FOLDER).join("probe.exe"), &["installed"]),
            ["start", program, arguments @ ..] => return start(Path::new(program), arguments),
            // What a program finds beside itself, and where it starts.
            ["beside", name] => {
                let own = std::env::current_exe().unwrap_or_default();
                let text = |path: PathBuf| fs::read_to_string(path).unwrap_or_default();
                format!(
                    "{} {}",
                    text(own.with_file_name(name)),
                    text(PathBuf::from(name))
                )
            }
            ["variable", name] => std::env::var(name).unwrap_or_else(|why| why.to_string()),
            ["read", path] => match fs::read_to_string(path) {
                Ok(text) => text,
                Err(why) => format!("{:?}", why.kind()),
            },
            // By the path older programs ask for and go on with.
            ["read-short", path] => match short(path).and_then(fs::read_to_string) {
                Ok(text) => text,
                Err(why) => why.to_string(),
            },
            ["write", path] => {
                format!("{:?}", fs::write(path, "written").map_err(|why| why.kind()))
            }
            ["rename", from, to] => {
                format!("{:?}", fs::rename(from, to).map_err(|why| why.kind()))
            }
            ["copy", from, to] => {
                format!(
                    "{:?}",
                    fs::copy(from, to).map(drop).map_err(|why| why.kind())
                )
            }
            ["list", path] => match fs::read_dir(path) {
                Ok(entries) => {
                    let mut names: Vec<String> = entries
                        .flatten()
                        .map(|entry| entry.file_name().to_string_lossy().into_owned())
                        .collect();
                    names.sort();
                    names.join("\n")
                }
                Err(why) => format!("{:?}", why.kind()),
            },
            ["volume"] => volume(null()),
            ["volume", root] => volume(HSTRING::from(*root).as_ptr()),
            ["wait"] => {
                // SAFETY: the call takes a number. The test ends this.
                unsafe { Sleep(INFINITE) };
                String::new()
            }
            ["programs"] => subkeys(w!("SOFTWARE")),
            ["window"] => window(),
            words => format!("nothing the probe does: {words:?}"),
        };
        match fs::write(ANSWER, said) {
            Ok(()) => 0,
            Err(_) => 1,
        }
    }

    /// Has another program answer.
    fn start(program: &Path, arguments: &[&str]) -> i32 {
        let mut command = std::process::Command::new(program);
        if let Some(folder) = program.parent() {
            command.current_dir(folder);
        }
        match command.args(arguments).status() {
            Ok(status) => status.code().unwrap_or(1),
            Err(why) => {
                let _ = fs::write(ANSWER, format!("starting {}: {why}", program.display()));
                1
            }
        }
    }

    /// Whether everything that was installed is there.
    fn installed() -> String {
        let is_there = [
            ("program", Path::new(FOLDER).join("probe.exe").is_file()),
            (
                "file of the system's folder",
                fs::read_to_string(r"C:\Windows\dsw-probe.ini").is_ok_and(|text| text == "probe"),
            ),
            ("key of the machine", has_value(HKEY_LOCAL_MACHINE)),
            ("key of the user", has_value(HKEY_CURRENT_USER)),
        ];
        let missing: Vec<&str> = (is_there.iter())
            .filter(|(_, is_there)| !is_there)
            .map(|(name, _)| *name)
            .collect();
        format!("missing: {missing:?}")
    }

    /// The path `path` with the short name of each folder that has one.
    fn short(path: &str) -> std::io::Result<String> {
        let mut room = [0u16; 1024];
        // SAFETY: the path ends with a zero, and the room is as long as said.
        let length = unsafe {
            GetShortPathNameW(
                HSTRING::from(path).as_ptr(),
                room.as_mut_ptr(),
                room.len() as u32,
            )
        };
        match length as usize {
            0 => Err(std::io::Error::last_os_error()),
            length => Ok(String::from_utf16_lossy(&room[..length.min(room.len())])),
        }
    }

    /// What the drive `root` can do: its system of files, and the longest name in it.
    fn volume(root: *const u16) -> String {
        let mut system = [0u16; 32];
        let mut longest = 0;
        // SAFETY: the root is null or ends with a zero, and the room is as long as said.
        let done = unsafe {
            GetVolumeInformationW(
                root,
                null_mut(),
                0,
                null_mut(),
                &mut longest,
                null_mut(),
                system.as_mut_ptr(),
                system.len() as u32,
            )
        };
        if done == 0 {
            return std::io::Error::last_os_error().to_string();
        }
        let end = system.iter().position(|unit| *unit == 0).unwrap_or(0);
        format!("{} {longest}", String::from_utf16_lossy(&system[..end]))
    }

    fn subkeys(path: *const u16) -> String {
        let mut names = Vec::new();
        let mut key = null_mut();
        // SAFETY: the path ends with a zero, and the room is as long as said.
        unsafe {
            if RegOpenKeyExW(HKEY_LOCAL_MACHINE, path, 0, KEY_READ, &mut key) != 0 {
                return String::new();
            }
            for index in 0.. {
                let mut room = [0u16; 256];
                let mut length = room.len() as u32;
                let found = RegEnumKeyExW(
                    key,
                    index,
                    room.as_mut_ptr(),
                    &mut length,
                    null(),
                    null_mut(),
                    null_mut(),
                    null_mut(),
                );
                if found != 0 {
                    break;
                }
                names.push(String::from_utf16_lossy(&room[..length as usize]));
            }
            RegCloseKey(key);
        }
        names.join("\n")
    }

    /// The titles of a window that is never shown, as it was made and after it changed.
    fn window() -> String {
        // SAFETY: every text ends with a zero, and the class is one of the system's.
        unsafe {
            let window = CreateWindowExW(
                0,
                w!("STATIC"),
                w!("Notepad"),
                WS_OVERLAPPEDWINDOW,
                0,
                0,
                100,
                100,
                null_mut(),
                null_mut(),
                null_mut(),
                null(),
            );
            let title = || {
                let mut room = [0u16; 64];
                let length = GetWindowTextW(window, room.as_mut_ptr(), room.len() as i32);
                String::from_utf16_lossy(&room[..length.max(0) as usize])
            };
            let first = title();
            SetWindowTextW(window, w!("notes.txt - Notepad"));
            format!("{first}\n{}", title())
        }
    }
}
