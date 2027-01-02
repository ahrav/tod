#[cfg(unix)]
use std::io::{self, PipeReader, PipeWriter};
#[cfg(unix)]
use std::os::fd::{AsRawFd, BorrowedFd};

#[cfg(target_os = "linux")]
pub fn send(socket: BorrowedFd<'_>, bytes: &[u8]) -> io::Result<usize> {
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

#[cfg(all(unix, not(target_os = "linux")))]
pub fn send(_: BorrowedFd<'_>, _: &[u8]) -> io::Result<usize> {
    Err(io::ErrorKind::Unsupported.into())
}

/// Waits for write readiness or a terminal event. The caller's write reports the outcome.
#[cfg(unix)]
pub fn wait_writable(fd: BorrowedFd<'_>) -> io::Result<()> {
    poll([fd], libc::POLLOUT).map(|_| ())
}

/// Waits for read readiness or a terminal event. The caller's read reports the outcome.
#[cfg(unix)]
pub fn wait_readable(fd: BorrowedFd<'_>) -> io::Result<()> {
    poll([fd], libc::POLLIN).map(|_| ())
}

/// Waits until one of two descriptors has read readiness or a terminal event, and returns which of them have.
#[cfg(unix)]
pub fn wait_either_readable(fds: [BorrowedFd<'_>; 2]) -> io::Result<[bool; 2]> {
    poll(fds, libc::POLLIN)
}

#[cfg(unix)]
fn poll<const N: usize>(fds: [BorrowedFd<'_>; N], events: libc::c_short) -> io::Result<[bool; N]> {
    let mut polled = fds.map(|fd| libc::pollfd {
        fd: fd.as_raw_fd(),
        events,
        revents: 0,
    });
    loop {
        // SAFETY: `polled` is `N` writable pollfds and `fds` keeps their descriptors open throughout the call.
        if unsafe { libc::poll(polled.as_mut_ptr(), N as libc::nfds_t, -1) } > 0 {
            return Ok(polled.map(|one| one.revents != 0));
        }
        let error = io::Error::last_os_error();
        if error.kind() != io::ErrorKind::Interrupted {
            return Err(error);
        }
    }
}

/// A pipe whose read end answers `WouldBlock` where the pipe is empty and a write end is open. The write end blocks.
#[cfg(unix)]
pub fn pipe() -> io::Result<(PipeReader, PipeWriter)> {
    let (output, input) = io::pipe()?;
    let mut on: libc::c_int = 1;
    // SAFETY: `FIONBIO` reads the one integer `on`, and `output` keeps its descriptor open throughout the call.
    if unsafe { libc::ioctl(output.as_raw_fd(), libc::FIONBIO, &raw mut on) } < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok((output, input))
}

/// The count of bytes that `fd` holds for its next reads, or 0 where the system refuses the count.
#[cfg(unix)]
#[must_use]
pub fn held(fd: BorrowedFd<'_>) -> u64 {
    let mut held: libc::c_int = 0;
    // SAFETY: `FIONREAD` writes the one integer `held`, and `fd` keeps its descriptor open throughout the call.
    unsafe { libc::ioctl(fd.as_raw_fd(), libc::FIONREAD, &raw mut held) };
    held.try_into().unwrap_or_default()
}

#[must_use]
pub fn open_flag() -> Option<i32> {
    #[cfg(target_os = "linux")]
    return Some(libc::O_NONBLOCK);
    #[cfg(not(target_os = "linux"))]
    None
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use std::io::{ErrorKind, Read, Write};
    use std::os::fd::AsFd;
    use std::os::unix::net::UnixStream;
    use std::time::Duration;

    #[test]
    fn a_pipe_counts_what_it_holds_and_its_read_end_waits_for_no_byte() {
        let (mut output, mut input) = super::pipe().unwrap();
        let empty = output.read(&mut [0]).map_err(|error| error.kind());
        assert_eq!(empty, Err(ErrorKind::WouldBlock));
        input.write_all(b"ab").unwrap();
        super::wait_readable(output.as_fd()).unwrap();
        assert_eq!(super::held(output.as_fd()), 2);
        output.read_exact(&mut [0; 2]).unwrap();
        drop(input);
        super::wait_readable(output.as_fd()).unwrap();
        assert_eq!(output.read(&mut [0]).unwrap(), 0, "the stream's end");
    }

    #[test]
    fn a_send_answers_its_count_and_would_block_on_a_full_socket() {
        let (mut end, mut peer) = UnixStream::pair().unwrap();
        assert_eq!(super::send(end.as_fd(), b"line\n").unwrap(), 5);
        let mut read = [0; 5];
        peer.set_nonblocking(true).unwrap();
        peer.read_exact(&mut read).expect("receive the sent line");
        assert_eq!(&read, b"line\n");
        end.set_nonblocking(true).unwrap();
        let full = loop {
            if let Err(error) = end.write(&[0; 4096]) {
                break error.kind();
            }
        };
        assert_eq!(full, ErrorKind::WouldBlock);
        end.set_nonblocking(false).unwrap();
        let (reply, replied) = std::sync::mpsc::channel();
        let sent = std::thread::scope(|scope| {
            scope.spawn(move || reply.send(super::send(end.as_fd(), &[0; 4096])));
            let sent = replied.recv_timeout(Duration::from_secs(10));
            sent.or_else(|_| {
                drop(peer);
                replied.recv()
            })
        });
        assert_eq!(
            sent.unwrap().map_err(|error| error.kind()),
            Err(ErrorKind::WouldBlock)
        );
    }
}
