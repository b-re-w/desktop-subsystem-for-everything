//! Calling a function of a library a package brings, in a program of the library's kind.
//!
//! The function asks the system's library for what it knows of the product and tells it what to
//! change, by the handle it is given. That one belongs to the program it is made in, so this one
//! makes its own, and tells it what the other knows ([`State`]).
//!
//! Many functions only find out what is to do and ask for the action that does it. The system's
//! library does none for a product that may change nothing, so those are written down here, and done
//! by the program that asked for the call.

use std::path::Path;
use std::sync::{Mutex, OnceLock, PoisonError};

use serde_json::{json, Value};
use windows_sys::core::{PCSTR, PCWSTR};
use windows_sys::Win32::System::ApplicationInstallationAndServicing::MSIHANDLE;
use windows_sys::Win32::System::LibraryLoader::{
    GetModuleHandleW, GetProcAddress, LoadLibraryExW, LOAD_WITH_ALTERED_SEARCH_PATH,
};
use windows_sys::Win32::System::Threading::GetCurrentThread;

use crate::msi::{wide, Result, Session};

/// What the two programs tell each other.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct State {
    pub costed: bool,
    pub properties: Vec<(String, String)>,
    /// The actions the function asked for, and what each is told.
    pub asked: Vec<(String, String)>,
}

impl State {
    pub fn write(&self, file: &Path) -> Result<()> {
        let text = json!({
            "costed": self.costed,
            "properties": self.properties,
            "asked": self.asked,
        })
        .to_string();
        std::fs::write(file, text).map_err(|why| format!("writing {}: {why}", file.display()))
    }

    pub fn read(file: &Path) -> Result<State> {
        let text = std::fs::read_to_string(file)
            .map_err(|why| format!("reading {}: {why}", file.display()))?;
        let value: Value = serde_json::from_str(&text)
            .map_err(|why| format!("reading {}: {why}", file.display()))?;
        let pairs = |name: &str| {
            let list = value.get(name).and_then(Value::as_array);
            list.into_iter()
                .flatten()
                .filter_map(|pair| {
                    let text = |at: usize| Some(pair.get(at)?.as_str()?.to_owned());
                    Some((text(0)?, text(1)?))
                })
                .collect()
        };
        Ok(State {
            costed: value.get("costed").and_then(Value::as_bool) == Some(true),
            properties: pairs("properties"),
            asked: pairs("asked"),
        })
    }
}

/// The actions of the package that are written down when they are asked for.
static KEPT: OnceLock<Vec<String>> = OnceLock::new();
static ASKED: Mutex<Vec<(String, String)>> = Mutex::new(Vec::new());
/// The way on to the system's own functions. The narrow one is never taken: the wide one does the
/// same.
static mut DO_ACTION: *mut std::ffi::c_void = std::ptr::null_mut();
static mut DO_ACTION_NARROW: *mut std::ffi::c_void = std::ptr::null_mut();

type DoAction = unsafe extern "system" fn(MSIHANDLE, PCWSTR) -> u32;

/// Calls `function` of `library`, and writes to `state` what it changed.
pub fn call(package: &str, library: &str, function: &str, state: &str) -> Result<u32> {
    let file = Path::new(state);
    let mut state = State::read(file)?;
    let session = Session::open(package)?;
    let tell = || {
        for (name, value) in &state.properties {
            if session.property(name) != *value {
                session.set(name, value);
            }
        }
    };
    tell();
    if state.costed {
        session.cost()?;
        tell();
    }
    let mut kept = Vec::new();
    for row in session.database().table("CustomAction", "Action Type")? {
        if row.number(2).unwrap_or(0) & 0x400 != 0 {
            kept.push(row.text(1));
        }
    }
    let _ = KEPT.set(kept);
    let letters = wide(library);
    let name = std::ffi::CString::new(function).map_err(|why| why.to_string())?;
    // SAFETY: every text ends with a zero, and a function a package names for this has this form.
    let code = unsafe {
        watch_actions()?;
        let library = LoadLibraryExW(
            letters.as_ptr(),
            std::ptr::null_mut(),
            LOAD_WITH_ALTERED_SEARCH_PATH,
        );
        if library.is_null() {
            let why = std::io::Error::last_os_error();
            return Err(format!("loading a library of the package: {why}"));
        }
        let function = GetProcAddress(library, name.as_ptr().cast())
            .ok_or_else(|| format!("a library of the package has no function {function}"))?;
        let function: unsafe extern "system" fn(MSIHANDLE) -> u32 = std::mem::transmute(function);
        function(session.handle())
    };
    state.properties = session.properties()?;
    state.asked = std::mem::take(&mut *ASKED.lock().unwrap_or_else(PoisonError::into_inner));
    state.write(file)?;
    Ok(code)
}

/// Is in front of the functions by which an action is asked for, from now on.
unsafe fn watch_actions() -> Result<()> {
    use dsw_detours::{
        DetourAttach, DetourTransactionBegin, DetourTransactionCommit, DetourUpdateThread,
    };
    // SAFETY: the process has this one thread that uses the library, which is loaded, and the
    // functions have the form of those they are in front of.
    unsafe {
        let msi = GetModuleHandleW(windows_sys::core::w!("msi.dll"));
        let find = |name: PCSTR| {
            GetProcAddress(msi, name).map_or(std::ptr::null_mut(), |function| {
                function as usize as *mut std::ffi::c_void
            })
        };
        DO_ACTION = find(windows_sys::core::s!("MsiDoActionW"));
        DO_ACTION_NARROW = find(windows_sys::core::s!("MsiDoActionA"));
        DetourTransactionBegin();
        DetourUpdateThread(GetCurrentThread());
        DetourAttach(&raw mut DO_ACTION, do_action as *mut std::ffi::c_void);
        DetourAttach(
            &raw mut DO_ACTION_NARROW,
            do_action_narrow as *mut std::ffi::c_void,
        );
        match DetourTransactionCommit() {
            0 => Ok(()),
            code => Err(format!(
                "getting ready for a library of the package: {}",
                crate::msi::said(code as u32)
            )),
        }
    }
}

unsafe extern "system" fn do_action(session: MSIHANDLE, action: PCWSTR) -> u32 {
    // SAFETY: the caller's own arguments; the place holds the system's function.
    unsafe {
        let length = if action.is_null() {
            0
        } else {
            (0..).take_while(|at| *action.add(*at) != 0).count()
        };
        let name = if length == 0 {
            String::new()
        } else {
            String::from_utf16_lossy(std::slice::from_raw_parts(action, length))
        };
        if KEPT.get().is_some_and(|kept| kept.contains(&name)) {
            // What it is told is in the property of its name, and may be another the next time.
            let told = crate::msi::property_of(session, &name);
            let mut asked = ASKED.lock().unwrap_or_else(PoisonError::into_inner);
            asked.push((name, told));
            return 0;
        }
        let real: DoAction = std::mem::transmute(DO_ACTION);
        real(session, action)
    }
}

unsafe extern "system" fn do_action_narrow(session: MSIHANDLE, action: PCSTR) -> u32 {
    if action.is_null() {
        // SAFETY: as in `do_action`.
        return unsafe { do_action(session, std::ptr::null()) };
    }
    // SAFETY: the caller's text ends with a zero. The names of a package's actions are plain
    // letters.
    unsafe {
        let name = std::ffi::CStr::from_ptr(action.cast()).to_string_lossy();
        do_action(session, wide(&name).as_ptr())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn w_fr11_two_programs_know_the_same_of_a_package() {
        let state = State {
            costed: true,
            properties: vec![("INSTALLDIR".into(), "C:\\App \"1\"\\".into())],
            asked: vec![("Do".into(), "a\tb\n".into())],
        };
        let file = std::env::temp_dir().join(format!("dsw-state-{}", std::process::id()));
        state.write(&file).unwrap();
        assert_eq!(State::read(&file), Ok(state));
        std::fs::remove_file(&file).unwrap();
    }
}
