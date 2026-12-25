//! `dsw-package`: installs a package of the system's installer (`.msi`) in the container it runs in.
//!
//! ```text
//! dsw-package install <package>                                  what `dsw install` runs for one
//! dsw-package call <package> <library> <function> <state file>   what it starts for each function
//! ```
//!
//! The system's own installer is a service that works outside of every container, so what it
//! installed would be the whole computer's. This program does what the package says with the rights
//! of the container and nothing more: it writes files, keys and shortcuts as any installer in the
//! sandbox does, and they are the app's own. A package is read here alone, never by a program
//! outside.
//!
//! - [`msi`]: the system's reader of packages, without its service.
//! - [`install`]: the actions of a package, in their order.
//! - [`cabinet`], [`files`], [`registry`], [`classes`], [`shortcuts`], [`services`]: what they do.
//! - [`custom`]: programs, libraries and scripts a package brings for its installation.
//! - [`call`]: calling a function of such a library, and [`script`]: running such a script.

#[cfg(windows)]
mod cabinet;
#[cfg(windows)]
mod call;
#[cfg(windows)]
mod classes;
#[cfg(windows)]
mod custom;
#[cfg(windows)]
mod files;
#[cfg(windows)]
mod install;
#[cfg(windows)]
mod msi;
#[cfg(windows)]
mod registry;
#[cfg(windows)]
mod script;
#[cfg(windows)]
mod services;
#[cfg(windows)]
mod shortcuts;

#[cfg(windows)]
fn main() {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let words: Vec<&str> = arguments.iter().map(String::as_str).collect();
    let com = dsx_base::com_apartment::ComApartment::enter();
    let done = match words.as_slice() {
        ["install", package] => install::install(package).map(|()| 0),
        ["call", package, library, function, state] => {
            call::call(package, library, function, state)
        }
        _ => Err("usage: dsw-package install <package>".into()),
    };
    let code = done.unwrap_or_else(|why| {
        eprintln!("{why}");
        1
    });
    drop(com);
    std::process::exit(code as i32);
}

#[cfg(not(windows))]
fn main() {}
