use std::io;

/// `forbid` sets the soft and the hard limit of `RLIMIT_CORE` to 0 and, on Linux, clears the process's dumpable flag.
pub fn forbid() -> io::Result<()> {
    let none = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: `none` is valid for reading throughout the call, and `libc::setrlimit` keeps no pointer to it.
    if unsafe { libc::setrlimit(libc::RLIMIT_CORE, &none) } != 0 {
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
