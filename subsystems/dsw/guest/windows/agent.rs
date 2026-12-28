//! `dswagent.exe`: tells the service (`dswservice.exe`), which starts it, of the windows of one session.
#![windows_subsystem = "windows"]

#[cfg(windows)]
#[path = "agent.mingw.rs"]
mod inside;

fn main() {
    #[cfg(windows)]
    inside::run();
}
