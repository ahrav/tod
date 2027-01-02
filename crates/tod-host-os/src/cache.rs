use std::fs::File;
use std::io;
use std::path::Path;

/// `F_SETSIG` selects the signal that Linux sends to a lease's holder when another open breaks the lease.
#[cfg(target_os = "linux")]
const F_SETSIG: libc::c_int = 10;

/// `F_GETSIG` reads that signal. Linux sets it to 0 when it ends the lease.
#[cfg(target_os = "linux")]
const F_GETSIG: libc::c_int = 11;

#[cfg(target_os = "linux")]
pub fn sole(path: &Path) -> io::Result<Option<File>> {
    use std::os::unix::fs::OpenOptionsExt;
    let opened = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path);
    let file = match opened {
        Ok(file) => file,
        Err(error) => return refused(&error),
    };
    leasing(file).map(Some).or_else(|error| refused(&error))
}

/// `lease` opens the file of the descriptor `pinned` for reading and takes a write lease through that open. It reaches
/// the file by `/proc/self/fd`, so a name that changed meanwhile leads to no other file.
///
/// # Errors
///
/// `lease` returns the OS error of a failed open or `fcntl` call, which is `EAGAIN` while another open of the file
/// stands, and `Unsupported` on every target other than Linux.
#[cfg(target_os = "linux")]
pub fn lease(pinned: &File) -> io::Result<File> {
    use std::os::{fd::AsRawFd, unix::fs::OpenOptionsExt};
    let mut options = File::options();
    options.read(true).custom_flags(libc::O_NONBLOCK);
    leasing(options.open(format!("/proc/self/fd/{}", pinned.as_raw_fd()))?)
}

#[cfg(not(target_os = "linux"))]
pub fn lease(_: &File) -> io::Result<File> {
    Err(io::ErrorKind::Unsupported.into())
}

#[cfg(target_os = "linux")]
fn leasing(file: File) -> io::Result<File> {
    use std::os::fd::AsRawFd;
    let fd = file.as_raw_fd();
    // SAFETY: `fcntl` with `F_SETSIG` takes one integer argument and reads no memory of the caller; `fd` stays open
    // across the call, since `file` owns it.
    if unsafe { libc::fcntl(fd, F_SETSIG, libc::SIGURG) } != 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: `fcntl` with `F_SETLEASE` takes one integer argument and reads no memory of the caller; `fd` stays
    // open across the call, since `file` owns it.
    if unsafe { libc::fcntl(fd, libc::F_SETLEASE, libc::F_WRLCK) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(file)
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

/// `again` asks for the write lease of `file`, which comes from `lease`, once more. `file` keeps the lease that it holds.
///
/// # Errors
///
/// `again` returns the OS error of a failed `fcntl` call, which is `EAGAIN` while another open of the file stands. It
/// returns `EAGAIN` too where the first lease ended ahead of the call, although the kernel then grants a new one.
#[cfg(target_os = "linux")]
pub fn again(file: &File) -> io::Result<()> {
    use std::os::fd::AsRawFd;
    let fd = file.as_raw_fd();
    // SAFETY: `fcntl` with `F_SETLEASE` takes one integer argument and reads no memory of the caller; the descriptor
    // stays open across the call, since `file` is borrowed for it.
    if unsafe { libc::fcntl(fd, libc::F_SETLEASE, libc::F_WRLCK) } != 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: `fcntl` with `F_GETSIG` takes no further argument, and `file` keeps the descriptor open across the call.
    match unsafe { libc::fcntl(fd, F_GETSIG) } {
        libc::SIGURG => Ok(()),
        _ => Err(io::Error::from_raw_os_error(libc::EAGAIN)),
    }
}

#[cfg(not(target_os = "linux"))]
pub fn again(_: &File) -> io::Result<()> {
    Err(io::ErrorKind::Unsupported.into())
}

/// `pinned` opens `path` by `O_PATH`. With `dir` it opens the entry below that directory, and a link at the last part of
/// `path` itself. Without `dir` it follows each link but those of `/proc` that lead to an open file, a root or a working
/// directory, since such a link can lead into the mounts of another process.
///
/// # Errors
///
/// `pinned` returns `ELOOP` at a link that it does not follow. With `dir` it returns `EXDEV` where a part of `path` stands
/// on another mount than `dir` or where `path` leads out of `dir`. It returns `ENOSYS` on a kernel without `openat2`, the
/// OS error of any other failed call, `InvalidInput` for a path that holds a NUL byte and `Unsupported` on every target
/// other than Linux.
#[cfg(target_os = "linux")]
pub fn pinned(dir: Option<&File>, path: &Path) -> io::Result<File> {
    use std::os::fd::{AsRawFd, FromRawFd};
    use std::os::unix::ffi::OsStrExt;
    let path = std::ffi::CString::new(path.as_os_str().as_bytes())?;
    let below = libc::RESOLVE_BENEATH | libc::RESOLVE_NO_SYMLINKS | libc::RESOLVE_NO_XDEV;
    let (fd, flag, resolve) = match dir {
        Some(dir) => (dir.as_raw_fd(), libc::O_NOFOLLOW, below),
        None => (libc::AT_FDCWD, 0, libc::RESOLVE_NO_MAGICLINKS),
    };
    // SAFETY: Each field of `open_how` is an integer, so all bits zero is a valid value.
    let mut how: libc::open_how = unsafe { std::mem::zeroed() };
    how.flags = (libc::O_PATH | libc::O_CLOEXEC | flag) as u64;
    how.resolve = resolve;
    let (call, size) = (libc::SYS_openat2, size_of_val(&how));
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
pub fn pinned(_: Option<&File>, _: &Path) -> io::Result<File> {
    Err(io::ErrorKind::Unsupported.into())
}

/// `tick` reads `CLOCK_REALTIME_COARSE` in seconds and nanoseconds. A kernel that stamps a file by its tick takes the
/// time that this clock shows.
///
/// # Errors
///
/// `tick` returns the OS error of a failed `clock_gettime`, and `Unsupported` on every target other than Linux.
#[cfg(target_os = "linux")]
#[allow(clippy::useless_conversion)] // Both fields of `timespec` have 32 bits on some targets.
pub fn tick() -> io::Result<(i64, i64)> {
    // SAFETY: Each field of `timespec` is an integer, so all bits zero is a valid value.
    let mut at: libc::timespec = unsafe { std::mem::zeroed() };
    // SAFETY: `at` is valid for writing throughout the call, and `libc::clock_gettime` keeps no pointer to it.
    match unsafe { libc::clock_gettime(libc::CLOCK_REALTIME_COARSE, &raw mut at) } {
        0 => Ok((at.tv_sec.into(), at.tv_nsec.into())),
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
