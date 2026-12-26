//! What a sandboxed program sees of the computer, as rules on names alone.
//!
//! An app of the sandbox has a drive and a registry of its own, kept in one folder and under one
//! key of the host. A program inside names `C:\Program Files\App`, and the file is in the app's
//! folder; it names `HKEY_LOCAL_MACHINE\SOFTWARE\App`, and the key is under the app's key. Of
//! the host it sees the system itself, which the app runs on, and the folders the user opened to it.
//! Everything else is not there.
//!
//! These rules are not what keeps the app in: the container the host's kernel puts it in does. A
//! program that gets round them is refused there.
//!
//! - [`copies`]: starting a program of a folder that was opened to the app.
//! - [`files`]: which file a path stands for.
//! - [`image`]: which libraries a program is loaded with.
//! - [`keys`]: which key of the registry a path stands for.
//! - [`shown`]: what the host's taskbar knows an app's windows by.
//! - [`told`]: what a program inside is told at its start.
//! - [`wire`]: how a program inside asks for a file of a folder that was opened to it.
//! - [`paths`]: comparing paths as the host's file system does.

pub mod copies;
pub mod files;
pub mod image;
pub mod keys;
pub mod paths;
pub mod shown;
pub mod told;
pub mod wire;
