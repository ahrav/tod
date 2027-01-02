use std::io::{self, PipeWriter, Read, Write};
use std::ptr::NonNull;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};

static STOPPED: AtomicBool = AtomicBool::new(false);
static WAKING: OnceLock<PipeWriter> = OnceLock::new();

/// `on_stop` registers `stop` for SIGTERM and SIGINT and returns a function that reads `STOPPED`. On the first
/// SIGTERM or SIGINT it handles, `stop` sets `STOPPED` and attempts a one-byte pipe write. The spawned thread calls
/// `wake` once if it reads that byte.
///
/// The host process must ignore `SIGPIPE`, as the Rust runtime sets before `main`. When every read end of the pipe is
/// closed, the write in `stop` then returns an error and `STOPPED` stays set. A host with the default action of
/// `SIGPIPE` ends itself at that write.
///
/// # Errors
///
/// `on_stop` returns the error of the pipe, of the thread's spawn or of `libc::sigaction`, and `AlreadyExists`
/// when an earlier call has set `WAKING`.
pub fn on_stop(wake: impl FnOnce() + Send + 'static) -> io::Result<fn() -> bool> {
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
        // async-signal-safe. `on_stop` initializes `WAKING` before installing `stop`, so `WAKING.get` in `stop` takes
        // the initialized, lock-free path. Every call in `stop` is panic-free and allocation-free.
        if unsafe { libc::sigaction(signal, &action, std::ptr::null_mut()) } != 0 {
            return Err(io::Error::last_os_error());
        }
    }
    Ok(|| STOPPED.load(Ordering::SeqCst))
}

/// `ignore_file_size` lets a write past the process's limit of a file's size fail with `EFBIG`, where the default action
/// of SIGXFSZ ends the process.
pub fn ignore_file_size() {
    // SAFETY: `signal` takes the system's own ignoring action and runs no code of this process.
    unsafe { libc::signal(libc::SIGXFSZ, libc::SIG_IGN) };
}

/// `errno` returns the address of the calling thread's `errno`, valid for the thread's life. It returns `None` on a
/// target other than Linux, Apple-vendor targets, FreeBSD, Android, NetBSD, or OpenBSD. On those targets, a pipe write
/// by `stop` can change the interrupted thread's `errno`.
fn errno() -> Option<NonNull<libc::c_int>> {
    // SAFETY: `libc::__errno_location` is async-signal-safe.
    #[cfg(target_os = "linux")]
    let at = unsafe { libc::__errno_location() };
    // SAFETY: `libc::__error` is async-signal-safe.
    #[cfg(any(target_vendor = "apple", target_os = "freebsd"))]
    let at = unsafe { libc::__error() };
    // SAFETY: `libc::__errno` is async-signal-safe.
    #[cfg(any(target_os = "android", target_os = "netbsd", target_os = "openbsd"))]
    let at = unsafe { libc::__errno() };
    #[cfg(not(any(
        target_os = "linux",
        target_vendor = "apple",
        target_os = "freebsd",
        target_os = "android",
        target_os = "netbsd",
        target_os = "openbsd"
    )))]
    let at = std::ptr::null_mut();
    NonNull::new(at)
}

extern "C" fn stop(_: libc::c_int) {
    // SAFETY: `at` points to the `errno` of the thread that runs `stop`.
    let held = errno().map(|at| (at, unsafe { at.read() }));
    if !STOPPED.swap(true, Ordering::SeqCst)
        && let Some(mut waking) = WAKING.get()
    {
        let _ = waking.write(&[0]);
    }
    if let Some((at, held)) = held {
        // SAFETY: `at` points to the `errno` of the thread that runs `stop`.
        unsafe { at.write(held) };
    }
}
