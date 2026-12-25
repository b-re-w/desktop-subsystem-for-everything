//! A connection to the host that the guest's first program opens for a program of a distribution:
//! an open descriptor, handed over a socket of the distribution's.

use std::io;
use std::mem::{size_of, zeroed};
use std::os::fd::{AsRawFd, BorrowedFd, FromRawFd, OwnedFd};
use std::os::unix::net::UnixStream;

/// Room for the one descriptor of a message.
type Room = [usize; 8];

/// A message of one byte, with room for a descriptor beside it.
fn message(byte: &mut u8, part: &mut libc::iovec, room: &mut Room) -> libc::msghdr {
    part.iov_base = std::ptr::from_mut(byte).cast();
    part.iov_len = 1;
    // SAFETY: plain data, for which all zeros is a value.
    let mut message: libc::msghdr = unsafe { zeroed() };
    message.msg_iov = part;
    message.msg_iovlen = 1;
    message.msg_control = room.as_mut_ptr().cast();
    // SAFETY: a size and no more.
    message.msg_controllen = unsafe { libc::CMSG_SPACE(size_of::<libc::c_int>() as u32) } as _;
    message
}

/// Hands `link` to the program at the other end of `to`, which gets a descriptor of its own. It
/// does not wait for one that takes nothing.
pub fn give(to: &UnixStream, link: BorrowedFd<'_>) -> io::Result<()> {
    let (mut byte, mut room) = (0, Room::default());
    // SAFETY: plain data, for which all zeros is a value.
    let mut part: libc::iovec = unsafe { zeroed() };
    let message = message(&mut byte, &mut part, &mut room);
    // SAFETY: the message has room for one header with one descriptor, which these write, and all
    // that it points at outlives the call.
    let sent = unsafe {
        let header = libc::CMSG_FIRSTHDR(&message);
        (*header).cmsg_level = libc::SOL_SOCKET;
        (*header).cmsg_type = libc::SCM_RIGHTS;
        (*header).cmsg_len = libc::CMSG_LEN(size_of::<libc::c_int>() as u32) as _;
        let fd = link.as_raw_fd();
        libc::CMSG_DATA(header)
            .cast::<libc::c_int>()
            .write_unaligned(fd);
        let flags = libc::MSG_NOSIGNAL | libc::MSG_DONTWAIT;
        libc::sendmsg(to.as_raw_fd(), &message, flags)
    };
    match sent {
        1 => Ok(()),
        _ => Err(io::Error::last_os_error()),
    }
}

/// Takes what [`give`] hands over. `None` when the other end closed without it.
pub fn take(from: &UnixStream) -> io::Result<Option<OwnedFd>> {
    let (mut byte, mut room) = (0, Room::default());
    // SAFETY: plain data, for which all zeros is a value.
    let mut part: libc::iovec = unsafe { zeroed() };
    let mut message = message(&mut byte, &mut part, &mut room);
    // SAFETY: all that the message points at outlives the call.
    while unsafe { libc::recvmsg(from.as_raw_fd(), &mut message, libc::MSG_CMSG_CLOEXEC) } < 0 {
        let error = io::Error::last_os_error();
        if error.kind() != io::ErrorKind::Interrupted {
            return Err(error);
        }
    }
    // SAFETY: the kernel wrote the headers it says are there, and a descriptor of this type is this
    // process's and nobody else's.
    unsafe {
        let header = libc::CMSG_FIRSTHDR(&message);
        let handed = !header.is_null()
            && (*header).cmsg_level == libc::SOL_SOCKET
            && (*header).cmsg_type == libc::SCM_RIGHTS;
        Ok(handed.then(|| {
            let fd = libc::CMSG_DATA(header).cast::<libc::c_int>();
            OwnedFd::from_raw_fd(fd.read_unaligned())
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::os::fd::AsFd;

    #[test]
    fn l_fr18_an_open_connection_is_handed_over() {
        let (ours, theirs) = UnixStream::pair().unwrap();
        let (mut host, link) = UnixStream::pair().unwrap();
        give(&ours, link.as_fd()).unwrap();
        drop(link);
        let mut link = UnixStream::from(take(&theirs).unwrap().unwrap());
        link.write_all(b"hello").unwrap();
        drop(link);
        let mut said = String::new();
        host.read_to_string(&mut said).unwrap();
        assert_eq!(said, "hello");
        drop(ours);
        assert!(take(&theirs).unwrap().is_none());
    }
}
