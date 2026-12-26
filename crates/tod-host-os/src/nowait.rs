#[cfg(unix)]
use std::{io, os::fd::BorrowedFd};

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

#[cfg(all(unix, not(target_os = "linux")))]
pub fn send(_: BorrowedFd<'_>, _: &[u8]) -> io::Result<usize> {
    Err(io::ErrorKind::Unsupported.into())
}

/// Waits for write readiness or a terminal event. The caller's write reports the outcome.
#[cfg(unix)]
pub fn wait_writable(fd: BorrowedFd<'_>) -> io::Result<()> {
    use std::os::fd::AsRawFd;
    let mut event = libc::pollfd {
        fd: fd.as_raw_fd(),
        events: libc::POLLOUT,
        revents: 0,
    };
    loop {
        // SAFETY: `event` is one writable pollfd and `fd` keeps its descriptor open throughout the call.
        if unsafe { libc::poll(&mut event, 1, -1) } > 0 {
            return Ok(());
        }
        let error = io::Error::last_os_error();
        if error.kind() != io::ErrorKind::Interrupted {
            return Err(error);
        }
    }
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
