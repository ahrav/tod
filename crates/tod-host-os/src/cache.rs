use std::fs::File;
use std::io;
use std::path::Path;

/// `F_SETSIG` selects the signal that Linux sends to a lease's holder when another open breaks the lease.
#[cfg(target_os = "linux")]
const F_SETSIG: libc::c_int = 10;

#[cfg(target_os = "linux")]
pub fn sole(path: &Path) -> io::Result<Option<File>> {
    use std::os::fd::AsRawFd;
    use std::os::unix::fs::OpenOptionsExt;
    let opened = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path);
    let file = match opened {
        Ok(file) => file,
        Err(error) => return refused(&error),
    };
    let fd = file.as_raw_fd();
    // SAFETY: `fcntl` with `F_SETSIG` takes one integer argument and reads no memory of the caller; `fd` stays open
    // across the call, since `file` owns it.
    if unsafe { libc::fcntl(fd, F_SETSIG, libc::SIGURG) } != 0 {
        return refused(&io::Error::last_os_error());
    }
    // SAFETY: `fcntl` with `F_SETLEASE` takes one integer argument and reads no memory of the caller; `fd` stays
    // open across the call, since `file` owns it.
    if unsafe { libc::fcntl(fd, libc::F_SETLEASE, libc::F_WRLCK) } != 0 {
        return refused(&io::Error::last_os_error());
    }
    Ok(Some(file))
}

#[cfg(target_os = "linux")]
fn refused(error: &io::Error) -> io::Result<Option<File>> {
    match error.raw_os_error() {
        Some(libc::EAGAIN) => Err(io::Error::from_raw_os_error(libc::EAGAIN)),
        _ => Ok(None),
    }
}

#[cfg(not(target_os = "linux"))]
pub fn sole(_: &Path) -> io::Result<Option<File>> {
    Ok(None)
}

#[cfg(target_os = "linux")]
pub fn drop_cached(file: &File) -> io::Result<bool> {
    use std::os::fd::AsRawFd;
    // SAFETY: `posix_fadvise` takes the descriptor and three integers and reads no memory of the caller; the
    // descriptor stays open across the call, since `file` is borrowed for it.
    let answer = unsafe { libc::posix_fadvise(file.as_raw_fd(), 0, 0, libc::POSIX_FADV_DONTNEED) };
    match answer {
        0 => Ok(true),
        number => Err(io::Error::from_raw_os_error(number)),
    }
}

#[cfg(not(target_os = "linux"))]
pub fn drop_cached(_: &File) -> io::Result<bool> {
    Ok(false)
}

/// `leased` returns `Ok(true)` when `F_GETLEASE` reports a write lease on `file`.
///
/// # Errors
///
/// `leased` returns the OS error of a failed `fcntl` call.
#[cfg(target_os = "linux")]
pub fn leased(file: &File) -> io::Result<bool> {
    use std::os::fd::AsRawFd;
    // SAFETY: `fcntl` with `F_GETLEASE` takes no further argument and reads no memory of the caller; the
    // descriptor stays open across the call, since `file` is borrowed for it.
    let answer = unsafe { libc::fcntl(file.as_raw_fd(), libc::F_GETLEASE) };
    match answer {
        held if held >= 0 => Ok(held == libc::F_WRLCK),
        _ => Err(io::Error::last_os_error()),
    }
}

#[cfg(not(target_os = "linux"))]
pub fn leased(_: &File) -> io::Result<bool> {
    Ok(false)
}
