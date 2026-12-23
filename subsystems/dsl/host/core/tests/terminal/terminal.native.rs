//! Linux and macOS: a pseudo terminal.

use std::fs::File;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Child, Command};
use std::ptr::null_mut;

pub struct Host {
    child: Child,
    screen: OwnedFd,
}

pub fn start(program: &Path, arguments: &[&str], rows: u16, cols: u16) -> (Host, File, File) {
    let (mut screen, mut inside) = (-1, -1);
    let mut size = cells(rows, cols);
    let size = std::ptr::from_mut(&mut size);
    // SAFETY: two descriptors to fill, no name or settings, and a size that is only read.
    let made = unsafe { libc::openpty(&mut screen, &mut inside, null_mut(), null_mut(), size) };
    assert_eq!(made, 0, "{}", std::io::Error::last_os_error());
    // SAFETY: both were made above, and each is its value's own.
    let (screen, inside) = unsafe { (OwnedFd::from_raw_fd(screen), OwnedFd::from_raw_fd(inside)) };
    // The program must not hold the terminal's own side open.
    // SAFETY: an open descriptor.
    unsafe { libc::fcntl(screen.as_raw_fd(), libc::F_SETFD, libc::FD_CLOEXEC) };
    let mut command = Command::new(program);
    command
        .args(arguments)
        .stdin(inside.try_clone().unwrap())
        .stdout(inside.try_clone().unwrap())
        .stderr(inside);
    // SAFETY: calls that may be made between a fork and an exec. They make the terminal the
    // program's own, so that a change of its size is told to it.
    unsafe {
        command.pre_exec(|| {
            if libc::setsid() < 0 || libc::ioctl(0, libc::TIOCSCTTY as _, 0) < 0 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        })
    };
    let child = command.spawn().unwrap();
    let side = || File::from(screen.try_clone().unwrap());
    let (keys, shown) = (side(), side());
    (Host { child, screen }, keys, shown)
}

impl Host {
    pub fn resize(&mut self, rows: u16, cols: u16) {
        // SAFETY: an open terminal and a size that is only read.
        let set = unsafe {
            libc::ioctl(
                self.screen.as_raw_fd(),
                libc::TIOCSWINSZ as _,
                &cells(rows, cols),
            )
        };
        assert_eq!(set, 0);
    }

    pub fn end(mut self) -> i32 {
        self.child.wait().unwrap().code().unwrap_or(-1)
    }
}

fn cells(rows: u16, cols: u16) -> libc::winsize {
    libc::winsize {
        ws_row: rows,
        ws_col: cols,
        ws_xpixel: 0,
        ws_ypixel: 0,
    }
}
