//! dsx-settings: DSX Settings for Linux. See the library documentation.

#[cfg(target_os = "linux")]
fn main() -> gtk::glib::ExitCode {
    dsx_settings::ui::run()
}

/// The window is built only on Linux; Windows and macOS have settings apps of their own.
#[cfg(not(target_os = "linux"))]
fn main() -> std::process::ExitCode {
    eprintln!("dsx-settings is the settings app for Linux; run it on Linux");
    std::process::ExitCode::FAILURE
}
