#[cfg(unix)]
pub fn restore_default() -> std::io::Result<()> {
    // SAFETY: `SIG_DFL` is a valid `signal` argument that selects the system's default action for `SIGCHLD`.
    let previous = unsafe { libc::signal(libc::SIGCHLD, libc::SIG_DFL) };
    if previous == libc::SIG_ERR {
        return Err(std::io::Error::last_os_error());
    }
    Ok(())
}
