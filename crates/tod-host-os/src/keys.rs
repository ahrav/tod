/// On Linux, `absent` asks for the id of the calling thread's own keyring, which makes none, and returns whether the
/// system answers that no such call exists. It returns `false` on every other target.
#[cfg(target_os = "linux")]
#[must_use]
pub fn absent() -> bool {
    let thread = libc::c_long::from(libc::KEY_SPEC_THREAD_KEYRING);
    let (ask, make): (libc::c_long, libc::c_long) = (libc::KEYCTL_GET_KEYRING_ID.into(), 0);
    // SAFETY: With `KEYCTL_GET_KEYRING_ID`, `keyctl` takes two integers by value and no pointer.
    let asked = unsafe { libc::syscall(libc::SYS_keyctl, ask, thread, make) };
    asked == -1 && std::io::Error::last_os_error().raw_os_error() == Some(libc::ENOSYS)
}

#[cfg(not(target_os = "linux"))]
#[must_use]
pub fn absent() -> bool {
    false
}
