//! Small pictures this process draws itself for the desktop: title bars, cursors, icons.

use std::fs::File;
use std::io;
use std::os::fd::{AsFd, FromRawFd, OwnedFd};
use std::os::unix::fs::FileExt;

use wayland_client::protocol::{
    wl_buffer::{self, WlBuffer},
    wl_shm::{self, WlShm},
    wl_shm_pool::WlShmPool,
};
use wayland_client::{delegate_noop, Connection, Dispatch, QueueHandle};

use super::State;

/// Says that a buffer is a [`picture`], which is used once.
pub struct Once;

/// A picture of premultiplied BGRA rows. It goes once the desktop has read it.
pub fn picture(
    shm: &WlShm,
    qh: &QueueHandle<State>,
    size: (u32, u32),
    bgra: &[u8],
) -> io::Result<WlBuffer> {
    let length = size.0 as usize * size.1 as usize * 4;
    if length == 0 || bgra.len() < length {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    // SAFETY: makes a file of memory, which is nobody else's.
    let raw = unsafe { libc::memfd_create(c"dsl-picture".as_ptr(), libc::MFD_CLOEXEC) };
    if raw < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: made just now.
    let file = File::from(unsafe { OwnedFd::from_raw_fd(raw) });
    file.write_all_at(&bgra[..length], 0)?;
    let pool = shm.create_pool(file.as_fd(), length as i32, qh, ());
    let buffer = pool.create_buffer(
        0,
        size.0 as i32,
        size.1 as i32,
        size.0 as i32 * 4,
        wl_shm::Format::Argb8888,
        qh,
        Once,
    );
    pool.destroy();
    Ok(buffer)
}

impl Dispatch<WlBuffer, Once> for State {
    fn event(
        _: &mut Self,
        buffer: &WlBuffer,
        event: wl_buffer::Event,
        _: &Once,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_buffer::Event::Release = event {
            buffer.destroy();
        }
    }
}

delegate_noop!(State: ignore WlShmPool);
