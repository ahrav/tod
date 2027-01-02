use std::io;

/// On Linux, `forbid` sets both limits of `RLIMIT_CORE` to 1 byte, or to 0 where the hard limit is already 0. On other
/// Unix targets, `forbid` sets both limits to 0. On Linux, `forbid` then disables process dumpability.
///
/// # Errors
///
/// `forbid` returns the OS error if `libc::getrlimit` or `libc::setrlimit` fails or, on Linux, if `libc::prctl` fails.
/// The limits that `libc::setrlimit` set stay in place after a failed `libc::prctl`.
pub fn forbid() -> io::Result<()> {
    let mut held = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: `held` is valid for writing throughout the call, and `libc::getrlimit` keeps no pointer to it.
    if unsafe { libc::getrlimit(libc::RLIMIT_CORE, &raw mut held) } != 0 {
        return Err(io::Error::last_os_error());
    }
    let cap = libc::rlim_t::from(cfg!(target_os = "linux"));
    let least = held.rlim_max.min(cap);
    let lowered = libc::rlimit {
        rlim_cur: least,
        rlim_max: least,
    };
    // SAFETY: `lowered` is valid for reading throughout the call, and `libc::setrlimit` keeps no pointer to it.
    if unsafe { libc::setrlimit(libc::RLIMIT_CORE, &raw const lowered) } != 0 {
        return Err(io::Error::last_os_error());
    }
    #[cfg(target_os = "linux")]
    {
        let dumpable: libc::c_ulong = 0;
        // SAFETY: With `PR_SET_DUMPABLE`, `libc::prctl` takes one more integer by value and no pointer.
        if unsafe { libc::prctl(libc::PR_SET_DUMPABLE, dumpable) } != 0 {
            return Err(io::Error::last_os_error());
        }
    }
    Ok(())
}

/// `raise_files` sets the soft limit of `RLIMIT_NOFILE` to its hard limit.
///
/// # Errors
///
/// `raise_files` returns the OS error if `libc::getrlimit` or `libc::setrlimit` fails.
pub fn raise_files() -> io::Result<()> {
    let (rlim_cur, rlim_max) = (0, 0);
    let mut held = libc::rlimit { rlim_cur, rlim_max };
    // SAFETY: `held` is valid for writing throughout the call, and `libc::getrlimit` keeps no pointer to it.
    if unsafe { libc::getrlimit(libc::RLIMIT_NOFILE, &raw mut held) } != 0 {
        return Err(io::Error::last_os_error());
    }
    held.rlim_cur = held.rlim_max;
    // SAFETY: `held` is valid for reading throughout the call, and `libc::setrlimit` keeps no pointer to it.
    match unsafe { libc::setrlimit(libc::RLIMIT_NOFILE, &raw const held) } {
        0 => Ok(()),
        _ => Err(io::Error::last_os_error()),
    }
}

/// `put` writes `bytes` through `out` itself, so it works where the process can open no further descriptor.
///
/// # Errors
///
/// `put` returns the OS error of a failed write, which is `EBADF` where `out` takes no write.
pub fn put(out: std::os::fd::BorrowedFd<'_>, bytes: &[u8]) -> io::Result<()> {
    use std::os::fd::{AsRawFd, FromRawFd};
    // SAFETY: The borrow keeps `out` open throughout the call, and `ManuallyDrop` leaves it open behind the call.
    let file = unsafe { std::fs::File::from_raw_fd(out.as_raw_fd()) };
    io::Write::write_all(&mut *std::mem::ManuallyDrop::new(file), bytes)
}
