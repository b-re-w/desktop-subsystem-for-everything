//! What the kernel's process is told of the guest's devices on a host whose kernel is Linux, Android's too, and how it
//! reaches the services of the subsystem there.

use dsx_transport::stream::{shut_down_both_ways, FramedConnection, StreamSocket};
use dsx_transport::Connection;
use std::io::{self, Read, Write};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::time::Duration;

/// What the subsystem calls things the user sees, and where the host's services are.
#[derive(Clone)]
pub struct Names {
    /// The guest, in the lines the log has of it and in the camera's prompts.
    pub guest: String,
    /// The subsystem's product name, which the camera portal shows the user.
    pub product: String,
    /// The guest's sound in the desktop's mixer: the name sound that no single app plays is
    /// listed under.
    pub sound: String,
    /// The subsystem's desktop entry id, which the mixer and the portals know it by, and the
    /// icon of the sound no single app plays.
    pub sound_identity: String,
    /// What each app's desktop entry id starts with, before its package name.
    pub app_prefix: String,
    /// The Unix socket of the host's service that says which app each output of the guest's
    /// sound plays, and takes the volumes the user sets; without it every app plays as one.
    pub app_audio: Option<String>,
    /// The Unix socket of the host's service that is told where the guest's programs listen for
    /// connections.
    pub listening_ports: Option<String>,
    /// The Unix socket of the host's service that asks what the guest's memory is, when the
    /// user's memory is counted.
    pub kernel_memory: Option<String>,
    /// The icon theme folder the apps' icons are installed in (`<folder>/<size>x<size>/apps`),
    /// whose icons the apps' lines show.
    pub app_programs: Option<PathBuf>,
    /// The Unix socket of the host's service that lends IIO buffers.
    pub sensor_buffers: Option<PathBuf>,
}

impl Default for Names {
    fn default() -> Self {
        Names {
            guest: "the guest".to_owned(),
            product: "Desktop Subsystem".to_owned(),
            sound: "Guest".to_owned(),
            sound_identity: "dsx".to_owned(),
            app_prefix: "dsx.".to_owned(),
            app_audio: None,
            listening_ports: None,
            kernel_memory: None,
            app_programs: None,
            sensor_buffers: None,
        }
    }
}

/// A connection to the host's service over its Unix socket at `place`, in the protocol's frames.
pub(crate) fn connect_service(place: &str) -> io::Result<Box<dyn Connection>> {
    let stream = dsx_transport::socket_path::connect(place)?;
    Ok(Box::new(FramedConnection::new(UnixSocket(stream))))
}

/// A Unix socket as a stream the protocol's frames go over.
struct UnixSocket(UnixStream);

impl Read for UnixSocket {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        self.0.read(buffer)
    }
}

impl Write for UnixSocket {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0.write(bytes)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.0.flush()
    }
}

impl StreamSocket for UnixSocket {
    fn set_read_timeout(&mut self, timeout: Option<Duration>) -> io::Result<()> {
        self.0.set_read_timeout(timeout)
    }

    fn shutdown(&mut self) {
        shut_down_both_ways(|how| self.0.shutdown(how));
    }

    fn try_clone(&self) -> io::Result<Self> {
        self.0.try_clone().map(UnixSocket)
    }
}
