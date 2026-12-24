//! Whether somebody uses the computer, as the host itself says.

#[cfg(target_os = "linux")]
#[path = "idle.linux.rs"]
mod host;
#[cfg(target_os = "macos")]
#[path = "idle.macos.rs"]
mod host;
#[cfg(windows)]
#[path = "idle.mingw.rs"]
mod host;

/// Calls `change` when the host becomes idle (`true`) and when it no longer is, for as long as
/// this process runs. The host is not asked in between.
pub fn listen(change: impl Fn(bool) + Send + Sync + 'static) -> Result<(), String> {
    host::listen(change)
}

#[cfg(all(test, not(target_os = "linux")))]
mod tests {
    #[test]
    fn l_nfr1_the_host_is_asked_to_say_when_it_is_idle() {
        assert_eq!(super::listen(|_| {}), Ok(()));
    }
}
