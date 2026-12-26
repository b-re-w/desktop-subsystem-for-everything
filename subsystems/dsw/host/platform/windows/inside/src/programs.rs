//! Programs that a program inside starts. The kernel keeps them in the same container and the
//! same job; they are given this library too, and are started from where they really are.

use std::ffi::{c_char, c_void};
use std::fs::File;
use std::os::windows::process::CommandExt;
use std::process::Command;

use dsw_view::files::Place;
use dsw_view::image::has_windows;
use dsw_view::paths::{below, join, same};
use dsw_view::told::Told;
use windows_sys::core::{BOOL, PCSTR, PCWSTR, PSTR, PWSTR};
use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, SetLastError, HANDLE};
use windows_sys::Win32::Security::SECURITY_ATTRIBUTES;
use windows_sys::Win32::Storage::FileSystem::{
    GetFileAttributesW, GetFullPathNameW, SearchPathW, FILE_ATTRIBUTE_DIRECTORY,
    INVALID_FILE_ATTRIBUTES,
};
use windows_sys::Win32::System::Threading::{
    ResumeThread, TerminateProcess, CREATE_NO_WINDOW, CREATE_SUSPENDED,
    EXTENDED_STARTUPINFO_PRESENT, PROCESS_INFORMATION, STARTF_TITLEISAPPID, STARTF_TITLEISLINKNAME,
    STARTUPINFOA, STARTUPINFOEXA, STARTUPINFOEXW, STARTUPINFOW,
};
use windows_sys::Win32::UI::Shell::SHELLEXECUTEINFOW;

use crate::files::attributes_at;
use crate::hook::{in_front, Hook};
use crate::refused::{refuse, Refused};
use crate::{copies, told, NARROW};

/// The letters up to the zero at the end; `None` for a null pointer or what is no text.
///
/// # Safety
///
/// The pointer is null or to letters that end with a zero.
pub unsafe fn text(letters: PCWSTR) -> Option<String> {
    if letters.is_null() {
        return None;
    }
    // SAFETY: the caller's promise.
    unsafe {
        let length = (0..).take_while(|at| *letters.add(*at) != 0).count();
        String::from_utf16(std::slice::from_raw_parts(letters, length)).ok()
    }
}

pub fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

/// A path the host fills in, whatever its length.
fn filled(fill: impl Fn(u32, PWSTR) -> u32) -> Option<String> {
    let mut room = vec![0u16; 300];
    loop {
        let length = fill(room.len() as u32, room.as_mut_ptr()) as usize;
        if length == 0 {
            return None;
        }
        if length < room.len() {
            return String::from_utf16(&room[..length]).ok();
        }
        room = vec![0; length + 1];
    }
}

/// `path` with its drive and folder, where it leaves them out.
pub fn full(path: &str) -> Option<String> {
    let path = wide(path);
    // SAFETY: the path ends with a zero, and the room is as long as said.
    filled(|length, room| unsafe {
        GetFullPathNameW(path.as_ptr(), length, room, std::ptr::null_mut())
    })
}

/// The program that `line` starts, as Windows finds it: a quoted name, or the shortest part of the
/// line up to a space that is a program.
fn named_by(line: &str) -> Option<String> {
    let find = |name: &str| {
        let (name, ending) = (wide(name), wide(".exe"));
        // SAFETY: both end with a zero, and the room is as long as said.
        let path = filled(|length, room| unsafe {
            SearchPathW(
                std::ptr::null(),
                name.as_ptr(),
                ending.as_ptr(),
                length,
                room,
                std::ptr::null_mut(),
            )
        })?;
        let path = full(&path)?;
        let letters = wide(&path);
        // SAFETY: the path ends with a zero.
        let attributes = unsafe { GetFileAttributesW(letters.as_ptr()) };
        (attributes != INVALID_FILE_ATTRIBUTES && attributes & FILE_ATTRIBUTE_DIRECTORY == 0)
            .then_some(path)
    };
    let line = line.trim_start();
    if let Some(quoted) = line.strip_prefix('"') {
        return find(quoted.split('"').next().unwrap_or(quoted));
    }
    line.match_indices([' ', '\t'])
        .map(|(at, _)| at)
        .chain([line.len()])
        .filter(|at| *at > 0)
        .find_map(|at| find(&line[..at]))
}

/// Where the kernel finds the file or folder at `path`, when that is not where the path says. The
/// loader of a new process looks for its files before this library is there to tell it. `offered`
/// answers for what is in a folder the user opened, which the kernel does not let it into.
fn actual(told: &Told, path: &str, offered: fn(&Told, &str) -> Option<String>) -> Option<String> {
    let path = told.seen(path);
    match told.file(&path, NARROW) {
        Place::Own(own) => Some(own),
        Place::System(own) => {
            // SAFETY: a program is started long after the kernel's functions were taken.
            unsafe { attributes_at(&own) }.is_ok().then_some(own)
        }
        Place::Offered => offered(told, &path),
        Place::Host => None,
    }
}

/// The program that installs packages here.
const PACKAGES: &str = "dsw-package.exe";

/// The part of the command line `line` after the program.
fn after_program(line: &str) -> &str {
    let line = line.trim_start();
    let end = match line.strip_prefix('"') {
        Some(rest) => rest.find('"').map(|at| at + 2),
        None => line.find([' ', '\t']),
    };
    end.map_or("", |at| line[at..].trim_start())
}

/// The program and the command line to start in place of the system's installer, when that is what
/// is at `path`: it has a service install the package, which works outside of the container.
fn instead_of_installer(told: &Told, path: &str, line: &str) -> Option<(String, Vec<u16>)> {
    let (folder, name) = path.rsplit_once('\\')?;
    if !same(name, "msiexec.exe") || below(folder, &told.system).is_none() {
        return None;
    }
    let program = join(&told.programs, PACKAGES);
    let line = format!("\"{program}\" msiexec {}", after_program(line));
    Some((program, wide(&line)))
}

/// Has the package `package` installed with `properties`, and gives what the system's installer
/// would have answered.
fn install(package: &str, properties: &str) -> u32 {
    let Some(told) = told() else {
        return INSTALL_FAILURE;
    };
    let ended = Command::new(join(&told.programs, PACKAGES))
        .arg("install")
        .arg(package)
        .raw_arg(properties)
        .creation_flags(CREATE_NO_WINDOW)
        .status();
    let code = ended.ok().and_then(|ended| ended.code());
    code.map_or(INSTALL_FAILURE, |code| code as u32)
}

const INSTALL_FAILURE: u32 = 1603;

/// Starts a program with `start`, which is given where the program and its folder really are,
/// and what the taskbar is to know its windows by, and gives it this library.
unsafe fn start(
    program: PCWSTR,
    line: PWSTR,
    flags: u32,
    folder: PCWSTR,
    made: *mut PROCESS_INFORMATION,
    start: impl Fn(PCWSTR, PWSTR, u32, PCWSTR, Option<&mut [u16]>, *mut PROCESS_INFORMATION) -> BOOL,
) -> BOOL {
    let Some(told) = told() else {
        return start(program, line, flags, folder, None, made);
    };
    // SAFETY: the caller's own arguments, and texts that outlive the calls.
    unsafe {
        let named = match text(program) {
            Some(program) => full(&program),
            None => text(line).and_then(|line| named_by(&line)),
        };
        if let Some(name) = named.as_deref().and_then(|path| path.rsplit('\\').next()) {
            if same(name, "pnputil.exe") && text(line).is_some_and(|line| installs_driver(&line)) {
                refuse(Refused::Driver, "pnputil.exe");
            }
        }
        let mut packages = (named.as_deref())
            .and_then(|path| instead_of_installer(told, path, &text(line).unwrap_or_default()));
        let (named, line, flags) = match &mut packages {
            // The system's shows no terminal.
            Some((path, line)) => (
                Some(path.clone()),
                line.as_mut_ptr(),
                flags | CREATE_NO_WINDOW,
            ),
            None => (named, line, flags),
        };
        // A program that is not found is left to the host, which says so in its own way.
        // The one in place of the system's installer is where it says, and not what the caller named.
        let there = named
            .as_deref()
            .and_then(|path| match packages.is_some() {
                true => Some(path.to_owned()),
                false => actual(told, path, copies::of_program),
            })
            .map(|path| wide(&path));
        let program = there.as_ref().map_or(program, |path| path.as_ptr());
        let folder_there = match text(folder) {
            Some(folder) => full(&folder),
            None => full("."),
        }
        .and_then(|path| actual(told, &path, copies::of_folder))
        .map(|path| wide(&path));
        let folder = folder_there.as_ref().map_or(folder, |path| path.as_ptr());

        // A program of a terminal would have it for the title there.
        let has_windows = named
            .as_deref()
            .and_then(|path| File::open(path).ok())
            .is_some_and(|mut file| has_windows(&mut file).unwrap_or(false));
        let mut window_id = has_windows.then(|| wide(&told.window_id));

        let mut own = PROCESS_INFORMATION::default();
        let unwanted = made.is_null();
        let made = if unwanted { &mut own } else { &mut *made };
        if start(
            program,
            line,
            flags | CREATE_SUSPENDED,
            folder,
            window_id.as_deref_mut(),
            made,
        ) == 0
        {
            return 0;
        }
        let library: Vec<u8> = told.library.bytes().chain([0]).collect();
        // One that cannot be told where its files are does not run: it would look for them on the
        // host, be refused, and break in ways nobody could explain.
        if !dsw_detours::put_in(made, &library, told.text().as_bytes(), CreateProcessW::real) {
            let why = GetLastError();
            TerminateProcess(made.hProcess, 1);
            CloseHandle(made.hThread);
            CloseHandle(made.hProcess);
            *made = PROCESS_INFORMATION::default();
            SetLastError(why);
            return 0;
        }
        if flags & CREATE_SUSPENDED == 0 {
            ResumeThread(made.hThread);
        }
        if unwanted {
            CloseHandle(made.hThread);
            CloseHandle(made.hProcess);
        }
        1
    }
}

/// What the caller says of the start, with `window_id` for what the taskbar is to know the
/// program's windows by. `None` when the caller says so itself, or there is nothing to say.
unsafe fn with_window_id(
    information: *const STARTUPINFOW,
    flags: u32,
    window_id: Option<&mut [u16]>,
) -> Option<STARTUPINFOEXW> {
    let window_id = window_id?;
    // SAFETY: the caller's structure, which is the longer one when the flags say so.
    unsafe {
        if information.is_null()
            || !(*information).lpTitle.is_null()
            || (*information).dwFlags & (STARTF_TITLEISAPPID | STARTF_TITLEISLINKNAME) != 0
        {
            return None;
        }
        let mut own = STARTUPINFOEXW::default();
        if flags & EXTENDED_STARTUPINFO_PRESENT != 0 {
            own = *information.cast::<STARTUPINFOEXW>();
        } else {
            own.StartupInfo = *information;
        }
        own.StartupInfo.dwFlags |= STARTF_TITLEISAPPID;
        own.StartupInfo.lpTitle = window_id.as_mut_ptr();
        Some(own)
    }
}

fn installs_driver(line: &str) -> bool {
    line.split_whitespace().any(|word| {
        ["/add-driver", "-add-driver", "-i", "/i", "-a", "/a"]
            .iter()
            .any(|asks| same(word, asks))
    })
}

/// Text in the user's code page as Windows' own text.
unsafe fn widened(letters: *const c_char) -> Option<Vec<u16>> {
    if letters.is_null() {
        return None;
    }
    // SAFETY: the text ends with a zero, and the room is as long as said.
    unsafe {
        let length = MultiByteToWideChar(0, 0, letters, -1, std::ptr::null_mut(), 0);
        let mut room = vec![0u16; length.max(1) as usize];
        MultiByteToWideChar(0, 0, letters, -1, room.as_mut_ptr(), length);
        Some(room)
    }
}

#[link(name = "kernel32")]
extern "system" {
    fn MultiByteToWideChar(
        page: u32,
        flags: u32,
        letters: *const c_char,
        length: i32,
        out: *mut u16,
        room: i32,
    ) -> i32;
}

pub static HOOKS: [&Hook; 3] = [
    &CreateProcessW::HOOK,
    &CreateProcessA::HOOK,
    &CreateProcessAsUserW::HOOK,
];

pub static SHELL: [&Hook; 1] = [&ShellExecuteExW::HOOK];

pub static INSTALLER: [&Hook; 2] = [&MsiInstallProductW::HOOK, &MsiInstallProductA::HOOK];

in_front! {
    fn MsiInstallProductW(package: PCWSTR, properties: PCWSTR) -> u32 {
        // SAFETY: the caller's own arguments.
        unsafe {
            match text(package) {
                Some(package) => install(&package, &text(properties).unwrap_or_default()),
                None => real(package, properties),
            }
        }
    }

    fn MsiInstallProductA(package: PCSTR, properties: PCSTR) -> u32 {
        // SAFETY: the caller's own arguments, and texts that end with a zero.
        unsafe {
            let [wide_package, properties_there] =
                [package, properties].map(|letters| widened(letters.cast()));
            let properties_there = properties_there.and_then(|letters| text(letters.as_ptr()));
            match wide_package.and_then(|letters| text(letters.as_ptr())) {
                Some(package) => install(&package, &properties_there.unwrap_or_default()),
                None => real(package, properties),
            }
        }
    }

    fn CreateProcessW(
        program: PCWSTR,
        line: PWSTR,
        process: *const SECURITY_ATTRIBUTES,
        thread: *const SECURITY_ATTRIBUTES,
        inherits: BOOL,
        flags: u32,
        variables: *const c_void,
        folder: PCWSTR,
        information: *const STARTUPINFOW,
        made: *mut PROCESS_INFORMATION,
    ) -> BOOL {
        // SAFETY: the caller's own arguments.
        unsafe {
            start(program, line, flags, folder, made, |program, line, flags, folder, id, made| {
                let own = with_window_id(information, flags, id);
                let information = own.as_ref().map_or(information, |own| &own.StartupInfo);
                real(
                    program, line, process, thread, inherits, flags, variables, folder,
                    information, made,
                )
            })
        }
    }

    fn CreateProcessA(
        program: PCSTR,
        line: PSTR,
        process: *const SECURITY_ATTRIBUTES,
        thread: *const SECURITY_ATTRIBUTES,
        inherits: BOOL,
        flags: u32,
        variables: *const c_void,
        folder: PCSTR,
        information: *const STARTUPINFOA,
        made: *mut PROCESS_INFORMATION,
    ) -> BOOL {
        // SAFETY: the caller's own arguments, and texts that outlive the call. The structures of
        // both kinds have the same fields in the same places, and only three are text.
        unsafe {
            let pointer = |text: &Option<Vec<u16>>| {
                text.as_ref().map_or(std::ptr::null(), |text| text.as_ptr())
            };
            let program = widened(program.cast());
            let mut line = widened(line.cast());
            let folder = widened(folder.cast());
            let mut wider = STARTUPINFOEXW::default();
            let mut texts = [None, None];
            if !information.is_null() {
                let size = ((*information).cb as usize).min(size_of::<STARTUPINFOEXA>());
                std::ptr::copy_nonoverlapping(
                    information.cast::<u8>(),
                    (&raw mut wider).cast::<u8>(),
                    size,
                );
                texts = [
                    widened((*information).lpDesktop.cast()),
                    widened((*information).lpTitle.cast()),
                ];
            }
            wider.StartupInfo.lpReserved = std::ptr::null_mut();
            wider.StartupInfo.lpDesktop = pointer(&texts[0]).cast_mut();
            wider.StartupInfo.lpTitle = pointer(&texts[1]).cast_mut();
            let line = line.as_mut().map_or(std::ptr::null_mut(), |line| line.as_mut_ptr());
            start(
                pointer(&program),
                line,
                flags,
                pointer(&folder),
                made,
                |program, line, flags, folder, id, made| {
                    let own = with_window_id(&wider.StartupInfo, flags, id);
                    let information = own.as_ref().unwrap_or(&wider);
                    CreateProcessW::real(
                        program,
                        line,
                        process,
                        thread,
                        inherits,
                        flags,
                        variables,
                        folder,
                        &information.StartupInfo,
                        made,
                    )
                },
            )
        }
    }

    fn CreateProcessAsUserW(
        user: HANDLE,
        program: PCWSTR,
        line: PWSTR,
        process: *const SECURITY_ATTRIBUTES,
        thread: *const SECURITY_ATTRIBUTES,
        inherits: BOOL,
        flags: u32,
        variables: *const c_void,
        folder: PCWSTR,
        information: *const STARTUPINFOW,
        made: *mut PROCESS_INFORMATION,
    ) -> BOOL {
        // SAFETY: the caller's own arguments.
        unsafe {
            start(program, line, flags, folder, made, |program, line, flags, folder, id, made| {
                let own = with_window_id(information, flags, id);
                let information = own.as_ref().map_or(information, |own| &own.StartupInfo);
                real(
                    user, program, line, process, thread, inherits, flags, variables, folder,
                    information, made,
                )
            })
        }
    }

    /// An installer that starts itself again as an administrator is started as it is: the service of
    /// the host that asks the user for that right would start it outside.
    fn ShellExecuteExW(asked: *mut SHELLEXECUTEINFOW) -> BOOL {
        // SAFETY: the caller's structure, which gets its own text back.
        unsafe {
            if asked.is_null() {
                return real(asked);
            }
            let verb = (*asked).lpVerb;
            if text(verb).is_some_and(|verb| same(&verb, "runas")) {
                (*asked).lpVerb = std::ptr::null();
            }
            let done = real(asked);
            (*asked).lpVerb = verb;
            done
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn w_fr11_the_systems_installer_is_replaced_by_the_sandboxs() {
        let told = Told {
            system: r"C:\Windows".into(),
            programs: r"C:\Program Files\DSW".into(),
            ..Told::default()
        };
        let instead = |path, line| {
            let (program, line) = instead_of_installer(&told, path, line)?;
            assert_eq!(program, r"C:\Program Files\DSW\dsw-package.exe");
            String::from_utf16(&line[..line.len() - 1]).ok()
        };
        let path = r"C:\Windows\SysWOW64\MsiExec.exe";
        let expected = r#""C:\Program Files\DSW\dsw-package.exe" msiexec /i "C:\a b.msi" /qn"#;
        for line in [
            r#"msiexec /i "C:\a b.msi" /qn"#,
            r#" "C:\Windows\SysWOW64\MsiExec.exe"  /i "C:\a b.msi" /qn"#,
        ] {
            assert_eq!(instead(path, line).as_deref(), Some(expected));
        }
        assert_eq!(instead(r"C:\App\msiexec.exe", "msiexec /i a"), None);
        assert_eq!(instead(r"C:\Windows\notepad.exe", "notepad"), None);
    }
}
