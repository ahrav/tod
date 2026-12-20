use std::io;
use std::os::fd::BorrowedFd;

#[cfg(target_os = "linux")]
pub fn send(socket: BorrowedFd<'_>, bytes: &[u8]) -> io::Result<usize> {
    use std::os::fd::AsRawFd;
    // SAFETY: The slice keeps `bytes.len()` bytes at `bytes.as_ptr()` valid for reading throughout `libc::send`.
    // `libc::send` treats the buffer as read-only and reads at most `bytes.len()` bytes. The borrow of `socket`
    // keeps the descriptor open throughout the call.
    let sent = unsafe {
        libc::send(
            socket.as_raw_fd(),
            bytes.as_ptr().cast(),
            bytes.len(),
            libc::MSG_DONTWAIT,
        )
    };
    usize::try_from(sent).map_err(|_| io::Error::last_os_error())
}

#[cfg(not(target_os = "linux"))]
pub fn send(_: BorrowedFd<'_>, _: &[u8]) -> io::Result<usize> {
    Err(io::ErrorKind::Unsupported.into())
}

#[must_use]
pub fn open_flag() -> Option<i32> {
    #[cfg(target_os = "linux")]
    return Some(libc::O_NONBLOCK);
    #[cfg(not(target_os = "linux"))]
    None
}
