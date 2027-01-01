//! `dswservice.exe`: the service of the guest's system that tells the host of the guest's windows.
#![windows_subsystem = "windows"]

#[cfg(windows)]
#[path = "account.mingw.rs"]
mod account;
#[cfg(windows)]
#[path = "service.mingw.rs"]
mod inside;
#[cfg(windows)]
#[path = "started.mingw.rs"]
mod started;

fn main() {
    #[cfg(windows)]
    inside::run();
}
