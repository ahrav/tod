//! `entries()` counts the calling thread's calls to the engine's `xMutexEnter` method. On a Linux target a
//! function in `.init_array` installs the counting method ahead of `main`. On every other target `entries()`
//! returns `None`.

/// The variable that lists waived arm keys separated by commas.
pub const WAIVED_ARMS: &str = "TOD_P1_WAIVED_ARMS";

/// Whether a comma-separated field of `TOD_P1_WAIVED_ARMS`, trimmed, equals `key`.
#[cfg_attr(
    target_os = "linux",
    allow(
        dead_code,
        reason = "the record store's cases judge no arm by this list on Linux"
    )
)]
pub fn waives(key: &str) -> bool {
    std::env::var(WAIVED_ARMS).is_ok_and(|keys| keys.split(',').any(|listed| listed.trim() == key))
}

#[cfg(target_os = "linux")]
mod count {
    use std::cell::Cell;
    use std::sync::OnceLock;

    use rusqlite::ffi;

    thread_local! {
        static ENTRIES: Cell<u64> = const { Cell::new(0) };
    }

    /// The engine's own mutex methods, which `install` reads once and keeps for the life of the process.
    static ENGINE: OnceLock<ffi::sqlite3_mutex_methods> = OnceLock::new();

    pub fn entries() -> u64 {
        ENTRIES.with(Cell::get)
    }

    unsafe extern "C" fn enter(mutex: *mut ffi::sqlite3_mutex) {
        ENTRIES.with(|entries| entries.set(entries.get() + 1));
        let engine = ENGINE
            .get()
            .and_then(|methods| methods.xMutexEnter)
            .expect("install keeps the engine's methods before it sets this method");
        // SAFETY: the engine passes a mutex that its own allocation method returned, and the engine's own enter
        // method takes that mutex.
        unsafe { engine(mutex) }
    }

    /// Initialization fills in the engine's mutex methods, and shutdown lets `sqlite3_config` read and replace
    /// them. A configuration call that fails leaves the count at zero.
    extern "C" fn install() {
        // SAFETY: the loader calls `install` ahead of `main`. Every field of the methods is an optional function
        // pointer, for which zero bytes are `None`, and each configuration call takes a pointer to methods that
        // live across the call.
        unsafe {
            if ffi::sqlite3_initialize() != ffi::SQLITE_OK
                || ffi::sqlite3_shutdown() != ffi::SQLITE_OK
            {
                return;
            }
            let mut methods: ffi::sqlite3_mutex_methods = std::mem::zeroed();
            let read = ffi::sqlite3_config(ffi::SQLITE_CONFIG_GETMUTEX, &raw mut methods);
            if read != ffi::SQLITE_OK
                || methods.xMutexEnter.is_none()
                || ENGINE.set(methods).is_err()
            {
                return;
            }
            let mut counting = methods;
            counting.xMutexEnter = Some(enter);
            ffi::sqlite3_config(ffi::SQLITE_CONFIG_MUTEX, &raw const counting);
        }
    }

    #[used]
    // SAFETY: the loader calls `install` once before `main` through `.init_array`; `install` uses the C ABI and
    // ignores any loader arguments.
    #[unsafe(link_section = ".init_array")]
    static INSTALL: extern "C" fn() = install;
}

/// The calling thread's count of calls to the engine's `xMutexEnter`, or `None` on a target other than Linux.
pub fn entries() -> Option<u64> {
    #[cfg(target_os = "linux")]
    return Some(count::entries());
    #[cfg(not(target_os = "linux"))]
    return None;
}

/// Returns `read()`. On a Linux target it first asserts that the calling thread's count rose across the call.
pub fn entered_in<T>(read: impl FnOnce() -> T) -> T {
    let entered = entries();
    let value = read();
    if cfg!(target_os = "linux") {
        assert!(
            entries() > entered,
            "the count of the engine's mutex entries rises across the read of the transaction state"
        );
    }
    value
}

#[cfg(target_os = "linux")]
macro_rules! engine_count {
    ($case:literal) => {{}};
}

#[cfg(not(target_os = "linux"))]
macro_rules! engine_count {
    ($case:literal) => {
        if crate::engine_mutex::waives("engine-count") {
            eprintln!(concat!(
                "passed over: ",
                $case,
                ": the count of the engine's mutex entries: the count stands on Linux targets alone"
            ));
        } else {
            panic!(concat!(
                "TOD_P1_WAIVED_ARMS does not list the key engine-count: ",
                $case,
                ": the count of the engine's mutex entries: the count stands on Linux targets alone"
            ));
        }
    };
}

pub(crate) use engine_count;
