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

/// `read_direct` sets `O_DIRECT` on `file`'s open description, reads up to 4,096 bytes at `at` and then clears the flag,
/// even if the read fails.
///
/// # Errors
///
/// `read_direct` returns the OS error of a failed `fcntl` call or of the failed read.
#[cfg(target_os = "linux")]
pub fn read_direct(file: &File, at: u64) -> io::Result<Vec<u8>> {
    use std::os::fd::AsRawFd;
    use std::os::unix::fs::FileExt;
    #[repr(align(4096))]
    struct Block([u8; 4_096]);
    let call = |command, flags: libc::c_int| {
        // SAFETY: `fcntl` with `F_GETFL` or `F_SETFL` takes at most one integer argument and reads no memory of the
        // caller; the descriptor stays open across the call, since `file` is borrowed for it.
        match unsafe { libc::fcntl(file.as_raw_fd(), command, flags) } {
            -1 => Err(io::Error::last_os_error()),
            answer => Ok(answer),
        }
    };
    let flags = call(libc::F_GETFL, 0)? & !libc::O_DIRECT;
    call(libc::F_SETFL, flags | libc::O_DIRECT)?;
    let mut block = Box::new(Block([0; 4_096]));
    let read = file.read_at(&mut block.0, at);
    call(libc::F_SETFL, flags)?;
    Ok(block.0[..read?].to_vec())
}

#[cfg(not(target_os = "linux"))]
pub fn read_direct(_: &File, _: u64) -> io::Result<Vec<u8>> {
    Err(io::ErrorKind::Unsupported.into())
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

/// `lock_index` takes an exclusive record lock on byte 128 of `index` and returns at once. SQLite holds a shared record
/// lock on that byte of a `-shm` file for each process that has the file attached.
///
/// # Errors
///
/// `lock_index` returns the OS error of a failed `fcntl` call. A conflicting lock of another process can yield `EACCES`
/// or `EAGAIN`.
#[cfg(target_os = "linux")]
pub fn lock_index(index: &File) -> io::Result<()> {
    use std::os::fd::AsRawFd;
    let lock = libc::flock {
        l_type: libc::F_WRLCK as libc::c_short,
        l_whence: libc::SEEK_SET as libc::c_short,
        l_start: 128,
        l_len: 1,
        l_pid: 0,
    };
    // SAFETY: `fcntl` with `F_SETLK` reads one `flock` record through the pointer; `lock` is that record, initialized
    // and alive across the call. The descriptor stays open across the call, since `index` is borrowed for it.
    match unsafe { libc::fcntl(index.as_raw_fd(), libc::F_SETLK, &raw const lock) } {
        -1 => Err(io::Error::last_os_error()),
        _ => Ok(()),
    }
}

#[cfg(not(target_os = "linux"))]
pub fn lock_index(_: &File) -> io::Result<()> {
    Err(io::ErrorKind::Unsupported.into())
}

/// `sync_file_range` can succeed while file metadata and the device's write cache remain unsynced. Call `File::sync_all`
/// before relying on the range after a power loss.
///
/// # Errors
///
/// `sync_range` returns the OS error of a failed `sync_file_range` call, and `InvalidInput` where `at` or `length` is
/// above `i64::MAX`.
#[cfg(target_os = "linux")]
pub fn sync_range(file: &File, at: u64, length: u64) -> io::Result<()> {
    use std::os::fd::AsRawFd;
    let whole = |value: u64| i64::try_from(value).map_err(|_| io::ErrorKind::InvalidInput);
    let (at, length) = (whole(at)?, whole(length)?);
    let flags = libc::SYNC_FILE_RANGE_WAIT_BEFORE
        | libc::SYNC_FILE_RANGE_WRITE
        | libc::SYNC_FILE_RANGE_WAIT_AFTER;
    // SAFETY: `sync_file_range` takes the descriptor and three integers and reads no memory of the caller; the
    // descriptor stays open across the call, since `file` is borrowed for it.
    match unsafe { libc::sync_file_range(file.as_raw_fd(), at, length, flags) } {
        0 => Ok(()),
        _ => Err(io::Error::last_os_error()),
    }
}

#[cfg(not(target_os = "linux"))]
pub fn sync_range(_: &File, _: u64, _: u64) -> io::Result<()> {
    Err(io::ErrorKind::Unsupported.into())
}
