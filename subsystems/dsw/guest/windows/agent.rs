//! `dswagent.exe`: tells the service (`dswservice.exe`), which starts it, of the windows of one session.
#![windows_subsystem = "windows"]

#[cfg(windows)]
#[path = "described.mingw.rs"]
mod described;
#[cfg(windows)]
#[path = "agent.mingw.rs"]
mod inside;
#[cfg(windows)]
#[path = "led.mingw.rs"]
mod led;
#[cfg(windows)]
#[path = "pictures.mingw.rs"]
mod pictures;
#[cfg(windows)]
#[path = "started.mingw.rs"]
mod started;
#[cfg(windows)]
#[path = "text.mingw.rs"]
mod text;

fn main() {
    #[cfg(windows)]
    inside::run();
}
