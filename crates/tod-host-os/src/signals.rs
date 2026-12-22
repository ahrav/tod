use std::io::{self, PipeWriter, Read, Write};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};

static STOPPED: AtomicBool = AtomicBool::new(false);
static WAKING: OnceLock<PipeWriter> = OnceLock::new();

/// `stopping` registers `stop` for SIGTERM and SIGINT and returns a function that reads `STOPPED`. On the first
/// SIGTERM or SIGINT it handles, `stop` sets `STOPPED` and attempts a one-byte pipe write. The spawned thread calls
/// `wake` once if it reads that byte.
///
/// # Errors
///
/// `stopping` returns the error of the pipe, of the thread's spawn or of `libc::sigaction`, and `AlreadyExists`
/// when an earlier call has set `WAKING`.
pub fn stopping(wake: impl FnOnce() + Send + 'static) -> io::Result<fn() -> bool> {
    let (mut woken, waking) = io::pipe()?;
    std::thread::Builder::new().spawn(move || {
        if woken.read_exact(&mut [0]).is_ok() {
            wake();
        }
    })?;
    WAKING
        .set(waking)
        .map_err(|_| io::Error::from(io::ErrorKind::AlreadyExists))?;
    // SAFETY: Each field of `libc::sigaction` is an integer, a signal set or an optional function pointer, and all
    // bits zero is a valid value of each.
    let mut action: libc::sigaction = unsafe { std::mem::zeroed() };
    action.sa_sigaction = stop as extern "C" fn(libc::c_int) as libc::sighandler_t;
    action.sa_flags = libc::SA_RESTART;
    for signal in [libc::SIGTERM, libc::SIGINT] {
        // SAFETY: `action` is valid for reading throughout the call, and `libc::sigaction` accepts a null pointer for
        // the old action. With `sa_flags` set to `SA_RESTART` alone, `libc::sigaction` expects the one-argument C
        // handler signature that `stop` implements. The atomic operations and the `write` call of `stop` are
        // async-signal-safe.
        if unsafe { libc::sigaction(signal, &action, std::ptr::null_mut()) } != 0 {
            return Err(io::Error::last_os_error());
        }
    }
    Ok(|| STOPPED.load(Ordering::SeqCst))
}

extern "C" fn stop(_: libc::c_int) {
    if !STOPPED.swap(true, Ordering::SeqCst)
        && let Some(mut waking) = WAKING.get()
    {
        let _ = waking.write(&[0]);
    }
}
