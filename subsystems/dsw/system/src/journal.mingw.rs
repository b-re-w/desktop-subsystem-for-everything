//! What changed on a disk of the host since somebody last looked, by the journal that NTFS keeps anyway.
//!
//! Any user may read it in the way that is used here. It then says which file changed and in which folder that is, by
//! their numbers alone, and names none.

use std::fs::File;
use std::io;
use std::os::windows::io::AsRawHandle;
use std::ptr::{null, null_mut};

use windows_sys::Win32::Foundation::{
    ERROR_INVALID_PARAMETER, ERROR_JOURNAL_DELETE_IN_PROGRESS, ERROR_JOURNAL_ENTRY_DELETED,
    ERROR_JOURNAL_NOT_ACTIVE,
};
use windows_sys::Win32::System::Ioctl::{
    FSCTL_QUERY_USN_JOURNAL, FSCTL_READ_UNPRIVILEGED_USN_JOURNAL, READ_USN_JOURNAL_DATA_V1,
    USN_JOURNAL_DATA_V0, USN_REASON_CLOSE, USN_REASON_OBJECT_ID_CHANGE, USN_RECORD_V3,
};
use windows_sys::Win32::System::IO::DeviceIoControl;

/// A place in the journal: everything before it was seen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Seen {
    pub journal: u64,
    pub next: i64,
}

fn ask<T>(any: &File, code: u32, given: Option<&T>, into: &mut [u64]) -> io::Result<usize> {
    let mut len = 0;
    let (from, from_len) = given.map_or((null(), 0), |it| {
        (std::ptr::from_ref(it).cast(), size_of::<T>() as u32)
    });
    // SAFETY: the handle is open and not one for work in the background, and what is given and the room are as long as
    // said.
    let done = unsafe {
        DeviceIoControl(
            any.as_raw_handle(),
            code,
            from,
            from_len,
            into.as_mut_ptr().cast(),
            size_of_val(into) as u32,
            &mut len,
            null_mut(),
        )
    };
    match done {
        0 => Err(io::Error::last_os_error()),
        _ => Ok(len as usize),
    }
}

/// Whether `why` says that there is no journal, or none any more that goes back so far.
fn is_gone(why: &io::Error) -> bool {
    let code = why.raw_os_error().unwrap_or(0) as u32;
    matches!(
        code,
        ERROR_JOURNAL_NOT_ACTIVE
            | ERROR_JOURNAL_DELETE_IN_PROGRESS
            | ERROR_JOURNAL_ENTRY_DELETED
            | ERROR_INVALID_PARAMETER
    )
}

/// Where the journal of the disk that `any` file or folder is on is now, and where it begins. `None` without a journal.
fn now(any: &File) -> io::Result<Option<(Seen, i64)>> {
    let mut room = [0u64; size_of::<USN_JOURNAL_DATA_V0>() / 8];
    match ask::<()>(any, FSCTL_QUERY_USN_JOURNAL, None, &mut room) {
        Ok(_) => {}
        Err(why) if is_gone(&why) => return Ok(None),
        Err(why) => return Err(why),
    }
    let [journal, first, next, ..] = room;
    let next = next as i64;
    Ok(Some((Seen { journal, next }, first as i64)))
}

/// The place where the journal is now. `None` for a disk that has none.
pub fn seen(any: &File) -> io::Result<Option<Seen>> {
    Ok(now(any)?.map(|(seen, _)| seen))
}

/// Tells `hears` of each change since `since`: the number of the file and that of its folder. Where the journal is then,
/// or `None` when it does not go back so far.
pub fn changed(
    any: &File,
    since: Seen,
    hears: &mut dyn FnMut(u64, u64),
) -> io::Result<Option<Seen>> {
    /// Neither that a file was closed nor a number that programs give it changes anything of a guest's.
    const ANYTHING: u32 = !(USN_REASON_CLOSE | USN_REASON_OBJECT_ID_CHANGE);
    let Some((now, first)) = now(any)? else {
        return Ok(None);
    };
    if now.journal != since.journal || since.next < first || since.next > now.next {
        return Ok(None);
    }
    let mut room = vec![0u64; 8 << 10];
    let mut next = since.next;
    while next < now.next {
        let asked = READ_USN_JOURNAL_DATA_V1 {
            StartUsn: next,
            ReasonMask: ANYTHING,
            ReturnOnlyOnClose: 0,
            Timeout: 0,
            BytesToWaitFor: 0,
            UsnJournalID: now.journal,
            MinMajorVersion: 3,
            MaxMajorVersion: 3,
        };
        let code = FSCTL_READ_UNPRIVILEGED_USN_JOURNAL;
        let len = match ask(any, code, Some(&asked), &mut room) {
            Ok(len) => len,
            // It went on so fast that what was next is gone.
            Err(why) if is_gone(&why) => return Ok(None),
            Err(why) => return Err(why),
        };
        let behind = room[0] as i64;
        let mut at = 8;
        while at + size_of::<USN_RECORD_V3>() <= len {
            // SAFETY: Windows put records there that are each at a multiple of 8, and this one is within what it gave.
            let record = unsafe { &*room.as_ptr().cast::<u8>().add(at).cast::<USN_RECORD_V3>() };
            let [file, folder] = [record.FileReferenceNumber, record.ParentFileReferenceNumber]
                .map(|it| low(&it.Identifier));
            hears(file, folder);
            if record.RecordLength == 0 {
                break;
            }
            at += record.RecordLength as usize;
        }
        if behind <= next {
            break;
        }
        next = behind;
    }
    Ok(Some(now))
}

/// The half of a file's number that NTFS uses.
pub fn low(id: &[u8; 16]) -> u64 {
    u64::from_le_bytes(std::array::from_fn(|index| id[index]))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::windows::fs::OpenOptionsExt;
    use windows_sys::Win32::Storage::FileSystem::FILE_FLAG_BACKUP_SEMANTICS;

    #[test]
    fn w_fr8_a_change_is_told_by_the_number_of_the_file_and_of_its_folder() {
        let folder = std::env::temp_dir().join(format!("dsw-journal-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let open = |path: &std::path::Path| {
            let mut options = std::fs::OpenOptions::new();
            let options = options.read(true).custom_flags(FILE_FLAG_BACKUP_SEMANTICS);
            options.open(path).unwrap()
        };
        let any = open(&folder);
        let Some(before) = seen(&any).unwrap() else {
            println!("NOT TESTED: the disk of this computer's temporary files has no journal");
            return;
        };
        let file = folder.join("new");
        std::fs::write(&file, "one").unwrap();
        let id = |file: &File| crate::listed::id(file).unwrap();
        let wanted = (id(&open(&file)), id(&any));
        let mut told = Vec::new();
        let mut hears = |file, folder| told.push((file, folder));
        let after = changed(&any, before, &mut hears).unwrap().unwrap();
        assert!(after.next > before.next && told.contains(&wanted));
        // It was seen, and another journal is not this one.
        let mut told = 0;
        let ids = wanted;
        changed(&any, after, &mut |file, folder| {
            told += usize::from((file, folder) == ids)
        })
        .unwrap()
        .unwrap();
        assert_eq!(told, 0);
        let other = Seen {
            journal: before.journal ^ 1,
            ..before
        };
        assert_eq!(changed(&any, other, &mut |_, _| {}).unwrap(), None);
        std::fs::remove_dir_all(folder).unwrap();
    }
}
