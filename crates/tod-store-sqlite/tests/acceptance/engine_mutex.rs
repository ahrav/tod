//! `entries()` counts the calling thread's calls to the engine's `xMutexEnter` method. On a Linux target a
//! function in `.init_array` installs the counting method ahead of `main`. On every other target `entries()`
//! returns `None`.

/// Whether a comma-separated field of `TOD_P1_WAIVED_ARMS`, trimmed, equals `key`.
pub fn waives(key: &str) -> bool {
    std::env::var("TOD_P1_WAIVED_ARMS")
        .is_ok_and(|keys| keys.split(',').any(|listed| listed.trim() == key))
}

macro_rules! waived_arm {
    ($key:literal, $line:expr) => {
        if crate::engine_mutex::waives($key) {
            eprintln!($line);
        } else {
            panic!(
                "TOD_P1_WAIVED_ARMS does not list the key {}: {}",
                $key,
                $line.trim_start_matches("passed over: ")
            );
        }
    };
}

macro_rules! engine_count {
    ($case:literal) => {
        if cfg!(not(target_os = "linux")) {
            crate::engine_mutex::waived_arm!(
                "engine-count",
                concat!(
                    "passed over: ",
                    $case,
                    ": the count of the engine's mutex entries: the count stands on Linux targets alone"
                )
            );
        }
    };
}

pub(crate) use {engine_count, waived_arm};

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
        // SAFETY: every field of the methods is an optional function pointer, for which zero bytes are `None`.
        let mut methods: ffi::sqlite3_mutex_methods = unsafe { std::mem::zeroed() };
        // SAFETY: the loader calls `install` ahead of `main`, where the process holds no connection and no
        // allocation of the engine. The first configuration call returns `SQLITE_MISUSE` on a started engine, so
        // `install` returns before the shutdown. Both `SQLITE_CONFIG_GETMUTEX` calls receive a valid pointer to
        // the writable `methods`.
        let read = unsafe {
            ffi::sqlite3_config(ffi::SQLITE_CONFIG_GETMUTEX, &raw mut methods) == ffi::SQLITE_OK
                && ffi::sqlite3_initialize() == ffi::SQLITE_OK
                && ffi::sqlite3_shutdown() == ffi::SQLITE_OK
                && ffi::sqlite3_config(ffi::SQLITE_CONFIG_GETMUTEX, &raw mut methods)
                    == ffi::SQLITE_OK
        };
        if !read || methods.xMutexEnter.is_none() {
            return;
        }
        if ENGINE.set(methods).is_err() {
            return;
        }
        let counting = ffi::sqlite3_mutex_methods {
            xMutexEnter: Some(enter),
            ..methods
        };
        // SAFETY: the engine stands shut down, and the call copies `counting`, which lives across the call.
        unsafe { ffi::sqlite3_config(ffi::SQLITE_CONFIG_MUTEX, &raw const counting) };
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

/// `entered` comes from an earlier `entries()` call on the same thread. `None` skips the count check.
#[track_caller]
pub fn assert_rose(entered: Option<u64>) {
    assert!(
        entered.is_none() || entries() > entered,
        "the count of the engine's mutex entries rises across the read of the transaction state"
    );
}
