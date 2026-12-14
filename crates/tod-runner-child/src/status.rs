//! One read of a child's state that leaves the child waitable.

use std::io;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum State {
    /// `waitid` filled no report at the time of the call.
    Running,
    /// `si_code` named an exit. The child stays waitable.
    Exited(Exit),
    /// `waitid` reported another child event, such as a traced child's stop.
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Exit {
    /// `CLD_EXITED`
    Code,
    /// `CLD_KILLED`
    Killed,
    /// `CLD_DUMPED`
    Dumped,
}

/// `read` polls `pid` once for an exit and leaves the child waitable. Under `WEXITED` the system also reports a
/// traced child's stop, so `read` returns `State::Exited` only for the `si_code` values `CLD_EXITED`, `CLD_KILLED`
/// and `CLD_DUMPED`.
pub(crate) fn read(pid: u32) -> io::Result<State> {
    // SAFETY: `waitid` writes one `siginfo_t` through its third argument, which points at `report`; `report`
    // remains live and writable throughout the call. Zero initialization gives `si_signo` and `si_code` defined
    // values even if `waitid` leaves them untouched. `P_PID` with `pid` names one process by its id, and the call
    // returns `ECHILD` for an id outside this process's children. `WEXITED` selects a child's exit, `WNOHANG`
    // makes the call return at once, and `WNOWAIT` leaves the child waitable, so its exit status stays for the
    // wait that collects it.
    let (answer, signal, code) = unsafe {
        let mut report: libc::siginfo_t = std::mem::zeroed();
        let flags = libc::WEXITED | libc::WNOHANG | libc::WNOWAIT;
        let answer = libc::waitid(libc::P_PID, pid, &raw mut report, flags);
        (answer, report.si_signo, report.si_code)
    };
    if answer != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(state_of(signal, code))
}

/// `signal` and `code` come from `si_signo` and `si_code` in the same `waitid` report.
pub(crate) fn state_of(signal: libc::c_int, code: libc::c_int) -> State {
    match code {
        _ if signal == 0 => State::Running,
        libc::CLD_EXITED => State::Exited(Exit::Code),
        libc::CLD_KILLED => State::Exited(Exit::Killed),
        libc::CLD_DUMPED => State::Exited(Exit::Dumped),
        _ => State::Other,
    }
}
