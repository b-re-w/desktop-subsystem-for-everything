//! What tells the host of the guest's windows. A service of the guest's system holds the way to the host
//! (`dsw-guest-link`), which nobody but the system itself may use. It has no windows and sees none: these are in the
//! sessions of the users. So it starts an agent in each session that somebody logged on to, with that user's rights, and
//! the agent tells it of the windows there.
//!
//! What does not need Windows for it is here: which windows the agent tells of ([`seen`]), what the service makes of it
//! ([`told`]), how the two talk ([`pipe`]), and when it is enough of starting again ([`falls`]). So is which app the text goes to that the
//! host's input method makes ([`typed`]), where a window is as the
//! user sees it ([`frame`]), what a window becomes by the host's ([`arrange`]), and which account the apps run in ([`account`]).
//! How an app's own pointer looks is in [`pointer`].

pub mod account;
pub mod arrange;
pub mod falls;
pub mod frame;
pub mod pipe;
#[cfg(windows)]
#[path = "placed.mingw.rs"]
pub mod placed;
pub mod pointer;
pub mod queue;
pub mod scale;
pub mod seen;
pub mod told;
pub mod typed;
