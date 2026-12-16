//! Both stores' acceptance targets share this module. A case calls `waived_arm!` where the host cannot run an
//! arm, and `engine_count!` ahead of its count checks. `entries()` gives the calling thread's count of calls to
//! the engine's `xMutexEnter` method: on a Linux target a function in `.init_array` installs the counting method
//! ahead of `main`, and on every other target `entries()` returns `None`.

fn listed(keys: &str, key: &str) -> bool {
    keys.split(',').any(|field| field.trim() == key)
}

/// `waives` returns `false` for every key where `TOD_P1_WAIVED_ARMS` is unset or holds invalid Unicode.
pub fn waives(key: &str) -> bool {
    std::env::var("TOD_P1_WAIVED_ARMS").is_ok_and(|keys| listed(&keys, key))
}

#[test]
fn a_waiver_list_matches_whole_trimmed_keys() {
    for (keys, key, found) in [
        ("", "length", false),
        ("sync", "length", false),
        ("len", "length", false),
        ("lengths", "length", false),
        ("length-sync", "length", false),
        ("length", "length", true),
        (" sync, length ,denied-open", "length", true),
        ("sync,,engine-count", "engine-count", true),
    ] {
        assert_eq!(listed(keys, key), found, "{keys:?} lists {key:?}");
    }
}

/// A case calls `waived_arm!(key, arm)` where the host cannot run the arm. Where `TOD_P1_WAIVED_ARMS` lists
/// `key`, the macro prints `passed over: <arm>` to standard error; otherwise it panics with a message that names
/// the variable, the key and the arm.
macro_rules! waived_arm {
    ($key:literal, $arm:expr) => {
        if crate::engine_mutex::waives($key) {
            eprintln!(concat!("passed over: ", $arm));
        } else {
            panic!(
                "TOD_P1_WAIVED_ARMS does not list the key {}: {}",
                $key, $arm
            );
        }
    };
}

macro_rules! engine_count {
    ($case:literal) => {
        if crate::engine_mutex::entries().is_none() {
            crate::engine_mutex::waived_arm!(
                "engine-count",
                concat!(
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
        let mut methods = ffi::sqlite3_mutex_methods {
            xMutexInit: None,
            xMutexEnd: None,
            xMutexAlloc: None,
            xMutexFree: None,
            xMutexEnter: None,
            xMutexTry: None,
            xMutexLeave: None,
            xMutexHeld: None,
            xMutexNotheld: None,
        };
        // SAFETY: `install` needs the engine to itself from its first configuration call to its last, and the
        // loader calls `install` before `main`. The first configuration call returns `SQLITE_MISUSE` on a
        // started engine, so `install` returns before the shutdown. Both `SQLITE_CONFIG_GETMUTEX` calls receive a
        // valid pointer to the writable `methods`.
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
        // `counting` holds the engine's own methods with `xMutexEnter` replaced by `enter`. `ENGINE` holds the
        // engine's own methods before this call, so `enter` increments the thread's count and then takes the
        // mutex with the engine's own `xMutexEnter`. A panic of `enter` aborts the process at the `extern "C"`
        // boundary.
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

/// `entered` comes from an earlier `entries()` call on the same thread, and `what` names the work between the
/// two calls. `None` skips the count check.
#[track_caller]
pub fn assert_rose(entered: Option<u64>, what: &str) {
    assert!(
        entered.is_none() || entries() > entered,
        "the count of the engine's mutex entries rises across {what}"
    );
}
