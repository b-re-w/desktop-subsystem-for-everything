//! Pictures this program draws itself, in memory that can be lent to the host as an app's.

use std::fs::File;
use std::io::{self, Write};
use std::os::fd::{AsRawFd, FromRawFd};

use smithay::reexports::wayland_server::protocol::wl_buffer::WlBuffer;

use crate::gfx::{Rect, XRGB8888};

/// A picture that never changes: another one takes its place.
#[derive(Debug)]
pub struct Own {
    start: *mut u8,
    length: usize,
    size: (u32, u32),
}

// SAFETY: the memory is this value's alone, and nobody writes there once it is made.
unsafe impl Send for Own {}
// SAFETY: as above.
unsafe impl Sync for Own {}

impl Own {
    pub const DRM: u32 = XRGB8888;

    /// The picture of `size` with these `pixels`.
    pub fn new(size: (u32, u32), pixels: &[u8]) -> io::Result<Own> {
        let length = size.0 as usize * size.1 as usize * 4;
        if length == 0 || pixels.len() != length {
            return Err(io::Error::other("a picture of another size"));
        }
        // SAFETY: a new descriptor, which is owned from here on.
        let made = unsafe { libc::memfd_create(c"dsl-title-bar".as_ptr(), libc::MFD_CLOEXEC) };
        if made < 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: as above.
        let mut file = unsafe { File::from_raw_fd(made) };
        file.write_all(pixels)?;
        // SAFETY: a new mapping of the whole file, at a place the kernel chooses.
        let start = unsafe {
            libc::mmap(
                std::ptr::null_mut(),
                length,
                libc::PROT_READ,
                libc::MAP_SHARED,
                file.as_raw_fd(),
                0,
            )
        };
        if start == libc::MAP_FAILED {
            return Err(io::Error::last_os_error());
        }
        Ok(Own {
            start: start.cast(),
            length,
            size,
        })
    }

    pub fn size(&self) -> (u32, u32) {
        self.size
    }

    pub fn stride(&self) -> usize {
        self.size.0 as usize * 4
    }

    pub fn bytes(&self) -> &[u8] {
        // SAFETY: mapped for as long as this lives, and never written again.
        unsafe { std::slice::from_raw_parts(self.start, self.length) }
    }

    /// The part's rows, one after the other.
    pub fn rows(&self, part: Rect, put: &mut dyn FnMut(&[u8]) -> io::Result<()>) -> io::Result<()> {
        let part = part.intersect(&Rect::sized(self.size.0, self.size.1));
        let mut rows = Vec::new();
        for row in self.bytes().chunks_exact(self.stride()) {
            rows.push(&row[part.left as usize * 4..part.right as usize * 4]);
        }
        put(&rows[part.top as usize..part.bottom as usize].concat())
    }
}

impl Drop for Own {
    fn drop(&mut self) {
        // SAFETY: mapped by `new`, and nothing refers to it any more.
        unsafe { libc::munmap(self.start.cast(), self.length) };
    }
}

/// What is drawn with the processor: by an app, or by this program.
#[derive(Debug, Clone)]
pub enum Drew {
    App(WlBuffer),
    Own(std::sync::Arc<Own>),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn x_fr9_a_part_of_an_own_picture_is_its_rows() {
        let pixels: Vec<u8> = (0..4 * 3 * 2).collect();
        let own = Own::new((3, 2), &pixels).unwrap();
        assert_eq!(own.bytes(), pixels);
        let part = Rect {
            left: 1,
            top: 1,
            right: 3,
            bottom: 2,
        };
        let mut rows = Vec::new();
        own.rows(part, &mut |bytes| {
            rows.extend_from_slice(bytes);
            Ok(())
        })
        .unwrap();
        assert_eq!(rows, pixels[16..24]);
        assert!(Own::new((3, 2), &pixels[1..]).is_err());
    }
}
