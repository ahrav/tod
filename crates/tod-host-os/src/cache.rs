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

/// `again` asks for the write lease of `file` once more. `file` keeps the lease that it holds.
///
/// # Errors
///
/// `again` returns the OS error of a failed `fcntl` call, which is `EAGAIN` while another open of the file stands.
#[cfg(target_os = "linux")]
pub fn again(file: &File) -> io::Result<()> {
    use std::os::fd::AsRawFd;
    // SAFETY: `fcntl` with `F_SETLEASE` takes one integer argument and reads no memory of the caller; the descriptor
    // stays open across the call, since `file` is borrowed for it.
    match unsafe { libc::fcntl(file.as_raw_fd(), libc::F_SETLEASE, libc::F_WRLCK) } {
        0 => Ok(()),
        _ => Err(io::Error::last_os_error()),
    }
}

#[cfg(not(target_os = "linux"))]
pub fn again(_: &File) -> io::Result<()> {
    Err(io::ErrorKind::Unsupported.into())
}

/// `beneath` opens the entry at `path` below the directory `dir` by `O_PATH`. It opens a link at the last part of
/// `path` itself.
///
/// # Errors
///
/// `beneath` returns `ELOOP` where an earlier part of `path` is a link, `EXDEV` where a part stands on another mount
/// than `dir`, `ENOSYS` on a kernel without `openat2`, and the OS error of any other failed call. It returns
/// `InvalidInput` for a path that holds a NUL byte and `Unsupported` on every target other than Linux.
#[cfg(target_os = "linux")]
pub fn beneath(dir: &File, path: &Path) -> io::Result<File> {
    use std::os::fd::{AsRawFd, FromRawFd};
    use std::os::unix::ffi::OsStrExt;
    let path = std::ffi::CString::new(path.as_os_str().as_bytes())?;
    // SAFETY: Each field of `open_how` is an integer, so all bits zero is a valid value.
    let mut how: libc::open_how = unsafe { std::mem::zeroed() };
    how.flags = (libc::O_PATH | libc::O_NOFOLLOW | libc::O_CLOEXEC) as u64;
    how.resolve = libc::RESOLVE_NO_SYMLINKS | libc::RESOLVE_NO_XDEV;
    let (call, fd, size) = (libc::SYS_openat2, dir.as_raw_fd(), size_of_val(&how));
    // SAFETY: `path` ends in a zero byte, `how` is initialized and `size` bytes long, and both outlive the call, which
    // keeps no pointer to them.
    let opened = unsafe { libc::syscall(call, fd, path.as_ptr(), &raw const how, size) };
    match i32::try_from(opened) {
        // SAFETY: `opened` is a new descriptor of this process, and the returned `File` is its only owner.
        Ok(opened @ 0..) => Ok(unsafe { File::from_raw_fd(opened) }),
        _ => Err(io::Error::last_os_error()),
    }
}

#[cfg(not(target_os = "linux"))]
pub fn beneath(_: &File, _: &Path) -> io::Result<File> {
    Err(io::ErrorKind::Unsupported.into())
}

/// `tick` reads `CLOCK_REALTIME_COARSE` in seconds and nanoseconds. A kernel that stamps a file by its tick takes the
/// time that this clock shows.
///
/// # Errors
///
/// `tick` returns the OS error of a failed `clock_gettime`, and `Unsupported` on every target other than Linux.
#[cfg(target_os = "linux")]
pub fn tick() -> io::Result<(i64, i64)> {
    let (tv_sec, tv_nsec) = (0, 0);
    let mut at = libc::timespec { tv_sec, tv_nsec };
    // SAFETY: `at` is valid for writing throughout the call, and `libc::clock_gettime` keeps no pointer to it.
    match unsafe { libc::clock_gettime(libc::CLOCK_REALTIME_COARSE, &raw mut at) } {
        0 => Ok((at.tv_sec, at.tv_nsec)),
        _ => Err(io::Error::last_os_error()),
    }
}

#[cfg(not(target_os = "linux"))]
pub fn tick() -> io::Result<(i64, i64)> {
    Err(io::ErrorKind::Unsupported.into())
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
