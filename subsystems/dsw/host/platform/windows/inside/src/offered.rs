//! Files of the folders the user opened to the app. The kernel refuses them to every program of the
//! sandbox, so the host's program opens each and hands the open file over; reading and writing it
//! goes straight to the kernel from there.

use dsw_view::told::Told;
use dsw_view::wire::{Answer, Ask, EXTENDED};
use windows_sys::Win32::Foundation::HANDLE;
use windows_sys::Win32::System::Pipes::{CallNamedPipeW, NMPWAIT_WAIT_FOREVER};

use crate::files::Request;
use crate::nt::{self, done, Outcome, Status};

fn ask(told: &Told, ask: &Ask) -> Answer {
    let refused = Answer {
        status: nt::ACCESS_DENIED,
        ..Answer::default()
    };
    if told.pipe.is_empty() {
        return refused;
    }
    let pipe: Vec<u16> = told.pipe.encode_utf16().chain([0]).collect();
    let question = ask.bytes();
    let mut answer = [0u8; 16];
    let mut read = 0;
    // SAFETY: the name ends with a zero, and both buffers are as long as said.
    let answered = unsafe {
        CallNamedPipeW(
            pipe.as_ptr(),
            question.as_ptr().cast(),
            question.len() as u32,
            answer.as_mut_ptr().cast(),
            answer.len() as u32,
            &mut read,
            NMPWAIT_WAIT_FOREVER,
        )
    };
    if answered != 0 && read as usize == answer.len() {
        Answer::read(&answer)
    } else {
        refused
    }
}

unsafe fn say(outcome: *mut Outcome, answer: &Answer) {
    if !outcome.is_null() {
        // SAFETY: the caller's structure.
        unsafe {
            *outcome = Outcome {
                status: answer.status as isize as *mut _,
                information: answer.information as usize,
            };
        }
    }
}

/// Opens or makes the file at `path`.
///
/// # Safety
///
/// The request's pointers are the caller's, as the kernel asks them to be.
pub unsafe fn open(told: &Told, request: &Request, path: &str) -> Status {
    let has_more = request.options & EXTENDED != 0
        && !request.extended.is_null()
        && request.extended_length as usize >= size_of::<u64>();
    let extended = if has_more {
        // SAFETY: the caller's structure, which is as long as it says and begins with this.
        unsafe { request.extended.cast::<u64>().read_unaligned() }
    } else {
        0
    };
    let answer = ask(
        told,
        &Ask::Open {
            path: path.to_owned(),
            access: request.access,
            attributes: request.attributes,
            share: request.share,
            disposition: request.disposition,
            options: request.options,
            extended,
        },
    );
    // SAFETY: the caller's promise.
    unsafe {
        if done(answer.status) {
            *request.handle = answer.file as usize as HANDLE;
        }
        say(request.outcome, &answer);
    }
    answer.status
}

/// Gives the open file `file` the name `path`, or that name too.
///
/// # Safety
///
/// `outcome` is null or the caller's structure.
pub unsafe fn rename(
    told: &Told,
    file: HANDLE,
    outcome: *mut Outcome,
    path: &str,
    flags: u32,
    link: bool,
) -> Status {
    let answer = ask(
        told,
        &Ask::Rename {
            file: file as usize as u64,
            path: path.to_owned(),
            flags,
            link,
        },
    );
    // SAFETY: the caller's promise.
    unsafe { say(outcome, &answer) };
    answer.status
}
