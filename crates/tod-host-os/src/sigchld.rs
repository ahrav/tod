#[cfg(unix)]
pub fn restore_default() -> std::io::Result<()> {
    // SAFETY: `SIG_DFL` is a valid `signal` argument that selects the system's default action for `SIGCHLD`.
    let previous = unsafe { libc::signal(libc::SIGCHLD, libc::SIG_DFL) };
    if previous == libc::SIG_ERR {
        return Err(std::io::Error::last_os_error());
    }
    Ok(())
}

/// `end_of` looks once for the end of the child `pid`, leaves the child waitable and returns whether it exited with
/// status 0. `None` stands for a child that runs, for a traced child's stop and for a refused look.
#[cfg(unix)]
#[must_use]
pub fn end_of(pid: u32) -> Option<bool> {
    let flags = libc::WEXITED | libc::WNOHANG | libc::WNOWAIT;
    // SAFETY: All bits zero is a valid `siginfo_t`, and `waitid` writes one through the pointer to the live `report`.
    // `si_status` reads an integer of it, which `waitid` or the zeros have set.
    let (answer, code, status) = unsafe {
        let mut report: libc::siginfo_t = std::mem::zeroed();
        let answer = libc::waitid(libc::P_PID, pid as libc::id_t, &raw mut report, flags);
        (answer, report.si_code, report.si_status())
    };
    let ends = [libc::CLD_EXITED, libc::CLD_KILLED, libc::CLD_DUMPED];
    (answer == 0 && ends.contains(&code)).then_some((code, status) == (libc::CLD_EXITED, 0))
}
