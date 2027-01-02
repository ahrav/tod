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
    poll(fd, libc::POLLOUT, -1).map(drop)
}

/// Waits for read readiness or a terminal event. The caller's read reports the outcome.
#[cfg(unix)]
pub fn wait_readable(fd: BorrowedFd<'_>) -> io::Result<()> {
    poll(fd, libc::POLLIN, -1).map(drop)
}

/// Waits as `wait_readable` does, for `millis` milliseconds at most, and returns whether the caller's read has an outcome.
#[cfg(unix)]
pub fn readable_within(fd: BorrowedFd<'_>, millis: libc::c_int) -> io::Result<bool> {
    poll(fd, libc::POLLIN, millis)
}

#[cfg(unix)]
fn poll(fd: BorrowedFd<'_>, events: libc::c_short, millis: libc::c_int) -> io::Result<bool> {
    let mut event = libc::pollfd {
        fd: fd.as_raw_fd(),
        events,
        revents: 0,
    };
    loop {
        // SAFETY: `event` is one writable pollfd and `fd` keeps its descriptor open throughout the call.
        let ready = unsafe { libc::poll(&mut event, 1, millis) };
        if ready >= 0 {
            return Ok(ready > 0);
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
    // SAFETY: `FIONBIO` reads the one integer `on`, and `output` keeps its descriptor open throughout the call. Haiku's
    // `ioctl` also reads the length 0 behind it, and other systems read no fourth argument.
    if unsafe { libc::ioctl(output.as_raw_fd(), libc::FIONBIO, &raw mut on, 0_usize) } < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok((output, input))
}

/// The count of bytes that the pipe `fd` holds for its next reads, or 0 where the system refuses the count. The system
/// counts in 32 bits, so the rest of a file past 4 GiB has no true count here.
#[cfg(unix)]
#[must_use]
pub fn held(fd: BorrowedFd<'_>) -> u64 {
    let mut held: u32 = 0;
    // SAFETY: `FIONREAD` writes the one integer `held` of 32 bits, and `fd` keeps its descriptor open throughout the
    // call. Haiku's `ioctl` also reads the length 0 behind it.
    unsafe { libc::ioctl(fd.as_raw_fd(), libc::FIONREAD, &raw mut held, 0_usize) };
    held.into()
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
        // A file counts as a pipe does, and no pipe of a process without a privilege holds 2 GiB.
        let place = std::env::current_exe().unwrap().with_extension("2-gib");
        let large = std::fs::File::create(&place).unwrap();
        std::fs::remove_file(place).unwrap();
        large.set_len(1 << 31).unwrap();
        assert_eq!(super::held(large.as_fd()), 1 << 31);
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
