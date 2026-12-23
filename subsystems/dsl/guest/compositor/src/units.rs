//! How a distribution starts the compositor, and how its apps find it.

/// Where a distribution finds the compositor.
const PROGRAM: &str = "/run/dsl/parts/compositor/dsl-compositor";

/// The displays the compositor answers, for apps of Wayland and of X11.
const WAYLAND: &str = "wayland-0";
const X11: &str = ":0";

/// The unit of the user's own systemd. The compositor serves one user, and its end ends no app's
/// start: the next one connects to it again.
pub const UNIT: &str = "dsl-compositor.service";

/// The unit's text. Without a desktop on the host (`/dev/host-dsl-windows`) nothing starts.
pub fn unit() -> String {
    format!(
        "\
[Unit]
Description=Shows the windows of apps on the host
Documentation=https://github.com/thisisthepy/desktop-subsystem-for-everything
ConditionPathExists=/dev/host-dsl-windows
StartLimitIntervalSec=0
[Service]
Type=notify
NotifyAccess=main
ExecStart={PROGRAM}
Environment=WAYLAND_DISPLAY={WAYLAND} DISPLAY={X11} DSL_DISTRIBUTION=%H
Restart=on-failure
"
    )
}

/// What every program the user's systemd starts is told, so that an app opens its windows here.
pub const ENVIRONMENT: &str = "/run/environment.d/60-dsl-windows.conf";

pub fn environment() -> String {
    format!("WAYLAND_DISPLAY={WAYLAND}\nDISPLAY={X11}\nXDG_SESSION_TYPE=wayland\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lfr4_apps_are_told_the_displays_the_compositor_answers() {
        for told in environment().lines().take(2) {
            assert!(unit().contains(told), "{told}");
        }
    }
}
