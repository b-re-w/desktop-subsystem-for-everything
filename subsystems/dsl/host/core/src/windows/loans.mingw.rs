//! The pages of the apps' that a guest lends the window manager.
//!
//! The guest's kernel sends each loan over a pipe of its own, to a place whose name only the
//! guest was told. The pages are lent for as long as that pipe is open here.

use std::fs::File;
use std::io::{self, BufReader};
use std::os::windows::io::{AsHandle, AsRawHandle, OwnedHandle};
use std::sync::{Arc, Mutex, PoisonError};

use dsx_memory::{Borrowed, Lent};
use dsx_process::link_listener::Carries;
use dsx_transport::accept_wait::{accept_each, Hold};
use dsx_transport::Stop;
use dsx_window::lent_pictures::Pages;
use windows_sys::Win32::Foundation::WAIT_OBJECT_0;
use windows_sys::Win32::System::Memory::{
    VirtualQuery, MEMORY_BASIC_INFORMATION, MEM_COMMIT, PAGE_GUARD, PAGE_NOACCESS,
};
use windows_sys::Win32::System::ProcessStatus::GetMappedFileNameW;
use windows_sys::Win32::System::Threading::{GetCurrentProcess, GetProcessId, WaitForSingleObject};

use crate::channels::{self, Caller};

/// The processes of the kernels whose connections this program was handed. Each is held open, so
/// Windows gives its number to no other process meanwhile.
#[derive(Default)]
pub struct Kernels(Mutex<Vec<Arc<OwnedHandle>>>);

fn number(process: &OwnedHandle) -> u32 {
    // SAFETY: an open handle.
    unsafe { GetProcessId(process.as_raw_handle()) }
}

fn has_ended(process: &OwnedHandle) -> bool {
    // SAFETY: an open handle, which is only looked at.
    unsafe { WaitForSingleObject(process.as_raw_handle(), 0) == WAIT_OBJECT_0 }
}

impl Kernels {
    pub fn add(&self, kernel: OwnedHandle) {
        let mut held = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        held.retain(|kernel| !has_ended(kernel));
        if !held.iter().any(|known| number(known) == number(&kernel)) {
            held.push(Arc::new(kernel));
        }
    }

    /// The kernel that has this number, if one of these does.
    fn numbered(&self, process: u32) -> Option<Arc<OwnedHandle>> {
        let held = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        held.iter()
            .find(|kernel| process != 0 && number(kernel) == process)
            .cloned()
    }
}

/// Pages of an app's, lent until this is dropped.
pub struct Loan {
    address: u64,
    pages: Borrowed,
    /// Its end tells the guest's kernel that nobody reads them any more.
    _pipe: Option<File>,
    _hold: Option<Hold>,
}

impl Pages for Loan {
    fn address(&self) -> u64 {
        self.address
    }
    fn at(&self) -> *const u8 {
        self.pages.as_ptr()
    }
    fn length(&self) -> usize {
        self.pages.len()
    }
}

/// Whether every page of `pages` can be read, and stays so whatever the app does: it is memory
/// that no file is behind, as a file may become shorter under whoever reads it.
fn stays(pages: &Borrowed) -> io::Result<()> {
    let (mut at, end) = (
        pages.as_ptr() as usize,
        pages.as_ptr() as usize + pages.len(),
    );
    while at < end {
        // SAFETY: plain data, for which zero is the start.
        let mut about: MEMORY_BASIC_INFORMATION = unsafe { std::mem::zeroed() };
        let size = size_of::<MEMORY_BASIC_INFORMATION>();
        // SAFETY: asks about an address, and writes into the local.
        if unsafe { VirtualQuery(at as *const _, &mut about, size) } == 0 {
            return Err(io::Error::last_os_error());
        }
        let hidden = about.Protect & (PAGE_NOACCESS | PAGE_GUARD) != 0;
        let mut name = [0u16; 8];
        // SAFETY: asks about an address of this process, and writes into the local.
        let file = unsafe {
            GetMappedFileNameW(
                GetCurrentProcess(),
                at as *const _,
                name.as_mut_ptr(),
                name.len() as u32,
            )
        };
        if about.State != MEM_COMMIT || hidden || file != 0 {
            return Err(io::Error::other("the lent pages are not plain memory"));
        }
        at = about.BaseAddress as usize + about.RegionSize;
    }
    Ok(())
}

/// The pages `lent` says, of the process `lender`.
fn borrow(lent: &Lent, lender: &OwnedHandle) -> io::Result<Loan> {
    let pages = Borrowed::new(lent, lender.as_handle())?;
    stays(&pages)?;
    Ok(Loan {
        address: lent.address,
        pages,
        _pipe: None,
        _hold: None,
    })
}

/// Where one guest's loans come, until this is dropped.
pub struct Loans(Stop);

impl Drop for Loans {
    fn drop(&mut self) {
        self.0.stop();
    }
}

impl Loans {
    /// Takes the loans that come to `link` with `key`, and gives each to `came`.
    pub fn listen(
        link: &str,
        key: (u64, u64),
        kernels: Arc<Kernels>,
        came: impl Fn(Loan) + Send + 'static,
    ) -> Result<Loans, String> {
        let place = format!("{link}.{:016x}{:016x}", key.0, key.1);
        let mut listener = channels::bind(&place, Carries::Bytes, Caller::Guest)?;
        let stop = Stop::new();
        let until = stop.clone();
        std::thread::Builder::new()
            .name("dsl-wm-loans".into())
            .spawn(move || {
                let say = |why: &dyn std::fmt::Display| {
                    eprintln!("dsl-wm: an app's pages do not come: {why}")
                };
                let ended = accept_each(
                    &mut listener,
                    |listener| listener.accept_pipe(),
                    &until,
                    |why| say(why),
                    |(pipe, client), hold| {
                        // A program that is no kernel of ours lends nothing.
                        let Some(kernel) = kernels.numbered(client) else {
                            return say(&"a program that is not the kernel's called");
                        };
                        let pipe = File::from(pipe);
                        let lent = Lent::read(&mut BufReader::new(&pipe));
                        match lent.and_then(|lent| borrow(&lent, &kernel)) {
                            Ok(mut loan) => {
                                loan._pipe = Some(pipe);
                                loan._hold = Some(hold);
                                came(loan);
                            }
                            Err(why) => say(&why),
                        }
                    },
                );
                if let Err(why) = ended {
                    say(&why);
                }
            })
            .map_err(|why| why.to_string())?;
        Ok(Loans(stop))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsx_memory::{Pool, PAGE, VIEW};

    fn this_process() -> OwnedHandle {
        // SAFETY: a handle that is always there, which is duplicated.
        unsafe { std::os::windows::io::BorrowedHandle::borrow_raw(GetCurrentProcess()) }
            .try_clone_to_owned()
            .unwrap()
    }

    #[test]
    fn l_fr4_lent_pages_stay_readable_when_the_app_gave_them_back() {
        let pool = Pool::create(VIEW).unwrap();
        pool.commit(0, VIEW).unwrap();
        pool.write(2 * PAGE, b"window").unwrap();
        let lent = Lent::new(&pool, 0x5f00_0000_3000, &[2 * PAGE, PAGE]).unwrap();
        let loan = borrow(&lent, &this_process()).unwrap();
        assert_eq!(
            (loan.address(), loan.length()),
            (0x5f00_0000_3000, 2 * PAGE as usize)
        );
        // The app shrinks its memory, and the guest ends.
        drop(pool);
        // SAFETY: inside what is lent.
        let read = unsafe { std::slice::from_raw_parts(loan.at(), loan.length()) };
        assert_eq!(&read[..6], b"window");
        assert_eq!(read.iter().filter(|byte| **byte != 0).count(), 6);
    }

    #[test]
    fn l_fr4_pages_with_a_file_behind_them_are_not_taken() {
        use windows_sys::Win32::System::Memory::{CreateFileMappingW, PAGE_READWRITE};
        let path = std::env::temp_dir().join(format!("dsl-lent-{}", std::process::id()));
        std::fs::write(&path, vec![1; VIEW as usize]).unwrap();
        let file = File::options().read(true).write(true).open(&path).unwrap();
        // SAFETY: an open file; the mapping's handle is this process's own.
        let section = unsafe {
            CreateFileMappingW(
                file.as_raw_handle(),
                std::ptr::null(),
                PAGE_READWRITE,
                0,
                0,
                std::ptr::null(),
            )
        };
        assert!(!section.is_null());
        let words = [0x1000, PAGE, 1, section as u64, 0, PAGE];
        let bytes: Vec<u8> = words.into_iter().flat_map(u64::to_le_bytes).collect();
        let lent = Lent::read(&mut &bytes[..]).unwrap();
        assert!(borrow(&lent, &this_process()).is_err());
        // SAFETY: made above, and nothing else closes it.
        unsafe { windows_sys::Win32::Foundation::CloseHandle(section) };
        drop(file);
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn l_fr4_only_a_kernel_this_program_was_handed_lends_pages() {
        let kernels = Kernels::default();
        assert!(kernels.numbered(std::process::id()).is_none());
        kernels.add(this_process());
        kernels.add(this_process());
        assert_eq!(kernels.0.lock().unwrap().len(), 1);
        assert!(kernels.numbered(std::process::id()).is_some());
        assert!(kernels.numbered(0).is_none());
    }
}
