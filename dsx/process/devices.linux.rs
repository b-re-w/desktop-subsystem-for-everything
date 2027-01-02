//! The guest's devices on Linux: the sound and the microphone through PipeWire (its PulseAudio
//! server, `pipewire-pulse`, which every Linux desktop's sound speaks), the video codecs
//! through Video4Linux2's memory-to-memory decoders, the cameras through Video4Linux2 (else the
//! desktop's camera portal, which also hands them over through PipeWire), and the sensors
//! through the kernel's IIO devices (else iio-sensor-proxy).
//!
//! Each device is opened when a connection of the guest wants it and closed when none does, and
//! each is followed by what the host says of it: the sound server's own stream callbacks, the
//! camera nodes' appearance in `/dev` and the portal's signals, an IIO buffer's samples. Nothing
//! is read on a timer.
//!
//! Each app's sound plays as that app in the desktop's sound mixer, under its desktop entry and
//! its icon, at the volume the guest gives it, and a volume the user sets there goes back to the
//! guest. Which app each output plays comes from the host's service over a Unix socket of its
//! own ([`Names::app_audio`]), which this program connects to when the guest first opens its
//! sound.
//!
//! An IIO device tells of a new reading only through its buffer, and setting a buffer up
//! writes files only root may write. The host's service that may do it lends this program the
//! open device node over its socket ([`Names::sensor_buffers`]). Without one, a sensor that
//! reports continuously is read at the rate the app asks for, which is the rate the guest
//! reports it at, and one that reports only on change comes from iio-sensor-proxy's signals.

use super::{app_name, FollowingApps, Log, AUDIO, CAMERA, VIDEO};
use dsx_base::identity::Identity;
use dsx_hal::app_audio::AppVolumes;
use dsx_hal::audio::host::{MixerNames, PulseAudio};
use dsx_hal::audio::AudioDevice;
use dsx_hal::camera::host::portal::HostCameras;
use dsx_hal::sensors::host::lend::SocketLender;
use dsx_hal::sensors::host::LinuxSensors;
#[cfg(not(feature = "pattern-video"))]
use dsx_hal::video::host::V4l2Decoders;
use dsx_kernel::links::served::ServedListener;
use dsx_transport::{Listener, Stop};
use std::path::Path;
use std::sync::{Arc, OnceLock};

#[path = "devices_names.linux.rs"]
mod names;
pub(crate) use names::connect_service;
pub use names::Names;

/// What each app's desktop entry id starts with, once the sound is served.
static APP_PREFIX: OnceLock<String> = OnceLock::new();
/// The icon of the sound no single app plays, once the sound is served.
static SHARED_ICON: OnceLock<String> = OnceLock::new();

/// The sizes an icon theme keeps an app's icon at.
const THEME_SIZES: [u32; 13] = [16, 22, 24, 32, 36, 48, 64, 72, 96, 128, 192, 256, 512];

/// An app's desktop entry id: the prefix, then its package name.
fn app_id(package: &str) -> String {
    let prefix = APP_PREFIX.get().map_or("", String::as_str);
    format!("{prefix}{package}")
}

/// An app's icon name: its own where the theme `theme` has it at any size, else the
/// subsystem's.
fn app_icon(package: &str, theme: Option<&Path>) -> String {
    let shared = || SHARED_ICON.get().cloned().unwrap_or_default();
    if !app_name(package) {
        return shared();
    }
    let id = app_id(package);
    let installed = theme.is_some_and(|theme| {
        THEME_SIZES.into_iter().any(|size| {
            theme
                .join(format!("{size}x{size}"))
                .join("apps")
                .join(format!("{id}.png"))
                .is_file()
        })
    });
    if installed {
        id
    } else {
        shared()
    }
}

/// A text the process keeps for as long as it runs, as the sound's names are.
fn kept(text: &str) -> &'static str {
    Box::leak(text.to_owned().into_boxed_str())
}

/// Serves the device the guest calls `name` on this thread, as long as the process lasts.
pub(super) fn serve(
    name: &str,
    listener: ServedListener,
    build: String,
    stop: Stop,
    log: Log,
    names: Names,
) {
    let identity = Identity {
        guest: kept(&names.guest),
        product: kept(&names.product),
        short: kept(&names.product),
        desktop_id: kept(&names.sound_identity),
    };
    match name {
        AUDIO => {
            let _ = APP_PREFIX.set(names.app_prefix.clone());
            let _ = SHARED_ICON.set(names.sound_identity.clone());
            let volumes = AppVolumes::new();
            let mixer = MixerNames {
                subsystem: identity.short,
                shared_label: kept(&names.sound),
                shared_id: identity.desktop_id,
                shared_icon: identity.desktop_id,
                app_id,
                app_icon,
            };
            let mut device = PulseAudio::new(Arc::clone(&volumes), mixer);
            if let Some(theme) = &names.app_programs {
                device = device.with_icon_theme(theme.clone());
            }
            let device: Arc<dyn AudioDevice> = Arc::new(device);
            let mut listener = FollowingApps::new(
                listener,
                names.app_audio.clone(),
                volumes,
                build.clone(),
                Arc::clone(&log),
                Arc::new(connect_service),
            );
            let listener: &mut dyn Listener = &mut listener;
            dsx_hal::audio::serve_port(listener, device, &build, &stop, log);
        }
        VIDEO => {
            #[cfg(not(feature = "pattern-video"))]
            let decoders = V4l2Decoders::new(Arc::clone(&log));
            #[cfg(feature = "pattern-video")]
            let decoders = dsx_hal::video_pattern::PatternDecoders;
            dsx_hal::video::serve(Box::new(listener), Arc::new(decoders), build, stop, log);
        }
        CAMERA => {
            let cameras = Arc::new(HostCameras::new(Arc::clone(&log), identity));
            dsx_hal::camera::serve(Box::new(listener), cameras, build, &names.guest, stop, log);
        }
        _ => {
            let lender = SocketLender::new(names.sensor_buffers.clone(), build.clone());
            let sensors = LinuxSensors::new(Box::new(lender));
            dsx_hal::sensors::serve(Box::new(listener), Arc::new(sensors), build, stop, log);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{app_icon, app_id, APP_PREFIX, SHARED_ICON};

    #[test]
    fn fr49_each_apps_sound_is_listed_under_its_own_desktop_entry() {
        let _ = APP_PREFIX.set("org.example.Guest.".to_owned());
        let _ = SHARED_ICON.set("org.example.Guest".to_owned());
        let prefix = APP_PREFIX.get().unwrap().clone();
        assert_eq!(
            app_id("com.example.player"),
            format!("{prefix}com.example.player")
        );
        // Without its icon in the theme, the app's line shows the subsystem's.
        let shared = SHARED_ICON.get().unwrap().clone();
        assert_eq!(app_icon("com.example.player", None), shared);
        // A name that is not an app's never names a file.
        assert_eq!(app_icon("../../etc/passwd", None), shared);
    }
}
