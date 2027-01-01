//! Windows: a handle of the process's own keeps its number from being another's.

use std::io;
use std::os::windows::io::{AsHandle, AsRawHandle, OwnedHandle};
use std::process::{Child, ExitStatus};

use windows_sys::Win32::System::Threading::TerminateProcess;

pub struct Process(OwnedHandle);

impl Process {
    pub fn of(process: &Child) -> io::Result<Process> {
        process.as_handle().try_clone_to_owned().map(Process)
    }

    pub fn end(&self) {
        // SAFETY: an open handle with every right. It does nothing to a process that ended.
        unsafe { TerminateProcess(self.0.as_raw_handle(), 1) };
    }

    pub fn wait(&self, process: &mut Child) -> io::Result<ExitStatus> {
        process.wait()
    }
}
