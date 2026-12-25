//! The installation that calls: what it was told, its log, and the user behind it.

use std::panic::{catch_unwind, AssertUnwindSafe};

use windows_sys::Win32::Foundation::{ERROR_INSTALL_FAILURE, ERROR_INSTALL_USEREXIT};
use windows_sys::Win32::System::ApplicationInstallationAndServicing::{
    MsiCloseHandle, MsiCreateRecord, MsiGetPropertyW, MsiProcessMessage, MsiRecordSetStringW,
    MsiSetMode, INSTALLMESSAGE_INFO, INSTALLMESSAGE_USER, MSIHANDLE, MSIRUNMODE_REBOOTATEND,
};

use crate::registry::wide;
use crate::stopping::{Answer, Asks, Over};

/// The buttons of a question, and the answers, as Windows' message boxes number them.
const YES_NO_CANCEL: i32 = 3;
const CANCEL: i32 = 2;
const YES: i32 = 6;
const NO: i32 = 7;

pub struct Installer(MSIHANDLE);

/// Runs an action, and gives what Windows Installer takes for how it went. A failure is in the
/// log; whether it ends the installation is the package's to say.
pub fn act(install: MSIHANDLE, action: impl FnOnce(&Installer) -> Result<(), Over>) -> u32 {
    let installer = Installer(install);
    // A panic must not go into Windows Installer's own code.
    match catch_unwind(AssertUnwindSafe(|| action(&installer))) {
        Ok(Ok(())) => 0,
        Ok(Err(Over::Cancelled)) => ERROR_INSTALL_USEREXIT,
        Ok(Err(Over::Failed(why))) => {
            installer.log(&why);
            ERROR_INSTALL_FAILURE
        }
        Err(_) => {
            installer.log("the action of DSL's setup panicked");
            ERROR_INSTALL_FAILURE
        }
    }
}

impl Installer {
    pub fn property(&self, name: &str) -> String {
        let name = wide(name);
        let mut length = 0;
        let mut empty = [0u16];
        // SAFETY: NUL-terminated text; with no room the call only says the length.
        unsafe { MsiGetPropertyW(self.0, name.as_ptr(), empty.as_mut_ptr(), &mut length) };
        length += 1;
        let mut text = vec![0u16; length as usize];
        // SAFETY: room of the length given.
        let read =
            unsafe { MsiGetPropertyW(self.0, name.as_ptr(), text.as_mut_ptr(), &mut length) };
        match read {
            0 => String::from_utf16_lossy(&text[..length as usize]),
            _ => String::new(),
        }
    }

    fn say(&self, kind: i32, text: &str) -> i32 {
        // Field 1 through a format, since field 0 reads brackets in the text as its own.
        let (format, text) = (wide("[1]"), wide(text));
        // SAFETY: a record of this function's, with NUL-terminated text, closed once.
        unsafe {
            let record = MsiCreateRecord(1);
            MsiRecordSetStringW(record, 0, format.as_ptr());
            MsiRecordSetStringW(record, 1, text.as_ptr());
            let answer = MsiProcessMessage(self.0, kind, record);
            MsiCloseHandle(record);
            answer
        }
    }

    pub fn log(&self, line: &str) {
        self.say(INSTALLMESSAGE_INFO, &format!("DSL: {line}"));
    }

    /// The installation ends by recommending a restart.
    pub fn restart_at_end(&self) -> Result<(), String> {
        // SAFETY: the handle of the installation that calls.
        match unsafe { MsiSetMode(self.0, MSIRUNMODE_REBOOTATEND, 1) } {
            0 => Ok(()),
            status => Err(format!(
                "Windows Installer takes no restart: {}",
                std::io::Error::from_raw_os_error(status as i32)
            )),
        }
    }
}

impl Asks for Installer {
    fn ask(&self, question: &str) -> Answer {
        match self.say(INSTALLMESSAGE_USER | YES_NO_CANCEL, question) {
            YES => Answer::End,
            NO => Answer::Wait,
            CANCEL => Answer::Cancel,
            // Nobody is there to answer.
            _ => Answer::End,
        }
    }

    fn log(&self, line: &str) {
        Installer::log(self, line);
    }
}
