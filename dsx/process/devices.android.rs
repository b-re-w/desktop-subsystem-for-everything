//! The guest's devices on Android. Android's sound, codecs, cameras and sensors are services of the device that a
//! program of an app reaches over Binder, and nothing of this program speaks to them yet. So the guest has none of
//! them: its connection to one is refused as to a device that is not there, and the log says which.

use super::Log;
use dsx_kernel::links::served::ServedListener;
use dsx_transport::Stop;

#[path = "devices_names.linux.rs"]
mod names;
pub(crate) use names::connect_service;
pub use names::Names;

/// Lets go of `listener`, which refuses whoever connects from then on, and says that the guest has no `name`.
pub(super) fn serve(
    name: &str,
    listener: ServedListener,
    _build: String,
    _stop: Stop,
    log: Log,
    _names: Names,
) {
    drop(listener);
    log(&format!(
        "the guest has no {name}: this program does not use Android's yet"
    ));
}
