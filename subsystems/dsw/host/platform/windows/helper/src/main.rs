//! `dsw-helper <process> <library>`: gives the suspended process its library before it runs.
//!
//! Only a program of the same word size can do that, so a program of 64 bits that starts one of 32
//! has the 32-bit kind of this do it, and the other way round. It ends with 0, or with the host's
//! number for what went wrong, and never shows a window: who started it waits for its end.
#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(windows)]
fn main() {
    use windows_sys::Win32::Foundation::{
        GetLastError, ERROR_GEN_FAILURE, ERROR_INVALID_PARAMETER,
    };
    use windows_sys::Win32::System::Threading::{OpenProcess, PROCESS_ALL_ACCESS};

    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let code = match arguments.as_slice() {
        [process, library] => match process.parse() {
            // SAFETY: the call checks the number, and who started this holds the process suspended.
            Ok(process) => unsafe {
                let process = OpenProcess(PROCESS_ALL_ACCESS, 0, process);
                let library: Vec<u8> = library.bytes().chain([0]).collect();
                if !process.is_null() && dsw_detours::put_library_in(process, &library) {
                    0
                } else {
                    match GetLastError() {
                        0 => ERROR_GEN_FAILURE,
                        code => code,
                    }
                }
            },
            Err(_) => ERROR_INVALID_PARAMETER,
        },
        _ => ERROR_INVALID_PARAMETER,
    };
    std::process::exit(code as i32);
}

#[cfg(not(windows))]
fn main() {}
