//! Puts the text that the host's input method makes into the app of the guest that the user types in, and tells the host of
//! the text that is there.
//!
//! It is a text service, the kind of program that Windows has for input methods, and Windows loads it into each app. It
//! makes no text itself and takes no key. What the host composes comes from the agent of the session ([`words`]) and goes
//! into the app as the composition of an input method, so the app shows it as it shows any. Apps that know only the older
//! way for input methods (IMM32) hear of it by that: Windows itself stands between for these.

pub mod words;

#[cfg(windows)]
#[path = "editor.mingw.rs"]
mod editor;
#[cfg(windows)]
#[path = "looks.mingw.rs"]
mod looks;
#[cfg(windows)]
#[path = "register.mingw.rs"]
pub mod register;
#[cfg(windows)]
#[path = "service.mingw.rs"]
pub mod service;
