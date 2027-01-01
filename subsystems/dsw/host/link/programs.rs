//! Having a program opened in the guest: what `dsw` says to the kernel's process, which waits at [`place`] as long as the
//! guest runs.

use std::time::Duration;

use dsx_guest_windows::types::envelope::Body;
use dsx_guest_windows::types::{OpenProgram, StopSystem};
use dsx_guest_windows::{decode, guest_connect, local_hello, send};
use dsx_process::link_listener::connect;
use dsx_transport::Connection;

pub const HELLO: Duration = Duration::from_secs(10);

/// Where the kernel's process waits. Each folder that DSW keeps its things in has a guest of its own, and so a place.
pub fn place() -> Result<String, String> {
    let folder = dsw_system::kept::folder()?;
    let folder = std::path::absolute(&folder).unwrap_or(folder);
    let name = folder.to_string_lossy().to_lowercase();
    // FNV-1a: it only tells a few names apart. Who may connect is for the pipe to say.
    let sum = name.bytes().fold(0xCBF2_9CE4_8422_2325_u64, |sum, byte| {
        (sum ^ u64::from(byte)).wrapping_mul(0x0100_0000_01B3)
    });
    Ok(format!(r"\\.\pipe\dsw-{sum:016x}"))
}

/// The guest that runs, for one program to be opened in it.
pub struct Guest(Box<dyn Connection>);

/// How a program ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Ended(pub u32);

impl Guest {
    /// `None` when no guest runs.
    pub fn find() -> Result<Option<Guest>, String> {
        let Ok(mut guest) = connect(&place()?) else {
            return Ok(None);
        };
        let own = local_hello(concat!("dsw ", env!("CARGO_PKG_VERSION")), "");
        guest_connect(&mut *guest, &own, HELLO).map_err(|why| why.to_string())?;
        Ok(Some(Guest(guest)))
    }

    fn next(&mut self) -> Result<Body, String> {
        let frame = self.0.recv(None);
        let frame = frame.map_err(|_| "the guest ended meanwhile".to_owned())?;
        decode(&frame).map_err(|why| why.to_string())
    }

    /// Opens `path`, as the guest has it, with `arguments` in `folder`. A guest that still starts opens it once it can.
    /// `opened` is called then, and this returns when the program ended.
    pub fn open(
        mut self,
        path: &str,
        arguments: &str,
        folder: &str,
        opened: impl FnOnce(),
    ) -> Result<Ended, String> {
        let asks = OpenProgram {
            request_id: 1,
            path: path.to_owned(),
            arguments: arguments.to_owned(),
            folder: folder.to_owned(),
        };
        let gone = |_| "the guest ended meanwhile".to_owned();
        send(&mut *self.0, Body::OpenProgram(asks)).map_err(gone)?;
        let mut opened = Some(opened);
        loop {
            match self.next()? {
                Body::ProgramOpened(told) if told.error.is_empty() => {
                    if let Some(opened) = opened.take() {
                        opened();
                    }
                }
                Body::ProgramOpened(told) => return Err(told.error),
                Body::ProgramEnded(told) => return Ok(Ended(told.code)),
                _ => {}
            }
        }
    }

    /// Has the guest's system end, and returns when it did. `told` is given what there is to say of it meanwhile: why it
    /// does not want to, or that it was ended, as it did not end by itself.
    pub fn stop(mut self, mut told: impl FnMut(&str)) -> Result<(), String> {
        send(&mut *self.0, Body::StopSystem(StopSystem { request_id: 1 }))
            .map_err(|why| why.to_string())?;
        loop {
            match self.0.recv(None) {
                Ok(frame) => {
                    if let Ok(Body::ProgramOpened(says)) = decode(&frame) {
                        told(&says.error);
                    }
                }
                Err(_) => return Ok(()),
            }
        }
    }
}
