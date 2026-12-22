//! `TOD_SYNCFAULT_STATEMENTS` names the output file and enables process-wide counters of the write-transaction
//! trace events whose text matches `META` or `SCHEMA` exactly.

use std::ffi::{CStr, c_char, c_int, c_uint, c_void};
use std::io::Write;
use std::ptr;
use std::sync::Mutex;

use rusqlite::auto_extension::register_auto_extension;
use rusqlite::ffi;

const FILE: &str = "TOD_SYNCFAULT_STATEMENTS";
const META: &[u8] = b"SELECT layout, form_level, clock_mark FROM main.meta WHERE id = 1";
const SCHEMA: &[u8] =
    b"SELECT type, name, tbl_name, sql FROM main.sqlite_schema ORDER BY type, name LIMIT ?1";

/// `BY` holds one entry per connection whose main database filename ends with `tod_store_sqlite::FILE_NAME`,
/// in registration order: its count of `META` events and, for each of its `SCHEMA` events, the `META` count
/// observed at that event.
static BY: Mutex<Vec<(u64, Vec<u64>)>> = Mutex::new(Vec::new());

unsafe extern "C" fn count(
    kind: c_uint,
    connection: *mut c_void,
    statement: *mut c_void,
    text: *mut c_void,
) -> c_int {
    if kind != ffi::SQLITE_TRACE_STMT || statement.is_null() || text.is_null() {
        return 0;
    }
    // SAFETY: For `SQLITE_TRACE_STMT`, SQLite supplies a statement pointer and a NUL-terminated trace string.
    // Both remain valid during the callback.
    let (sql, state) = unsafe {
        let db = ffi::sqlite3_db_handle(statement.cast::<ffi::sqlite3_stmt>());
        let sql = CStr::from_ptr(text.cast::<c_char>()).to_bytes();
        (sql, ffi::sqlite3_txn_state(db, ptr::null()))
    };
    if state == ffi::SQLITE_TXN_WRITE && (sql == META || sql == SCHEMA) {
        let mut by = BY.lock().expect("the connections' counts");
        if let Some((judged, compared)) = by.get_mut(connection.addr()) {
            if sql == META {
                *judged += 1;
            } else {
                compared.push(*judged);
            }
        }
    }
    0
}

unsafe extern "C" fn watch(
    db: *mut ffi::sqlite3,
    _: *mut *mut c_char,
    _: *const ffi::sqlite3_api_routines,
) -> c_int {
    // SAFETY: SQLite supplies the connection it is opening, and the name it returns for the main database
    // stays valid while the connection is open.
    unsafe {
        let name = ffi::sqlite3_db_filename(db, c"main".as_ptr());
        if name.is_null() {
            return ffi::SQLITE_OK;
        }
        let file = tod_store_sqlite::FILE_NAME.as_bytes();
        if !CStr::from_ptr(name).to_bytes().ends_with(file) {
            return ffi::SQLITE_OK;
        }
        let mut by = BY.lock().expect("the connections' counts");
        let order = ptr::without_provenance_mut(by.len());
        by.push((0, Vec::new()));
        ffi::sqlite3_trace_v2(db, ffi::SQLITE_TRACE_STMT, Some(count), order)
    }
}

pub fn start() {
    if std::env::var_os(FILE).is_some() {
        // SAFETY: `watch` only installs a trace callback on the connection SQLite supplies.
        let registered = unsafe { register_auto_extension(watch) };
        registered.expect("register the statement counter");
    }
}

pub fn report() {
    let Some(file) = std::env::var_os(FILE) else {
        return;
    };
    let by = BY.lock().expect("the connections' counts");
    let connections: Vec<String> = by
        .iter()
        .map(|(judged, compared)| {
            let shown: Vec<String> = compared.iter().take(8).map(u64::to_string).collect();
            format!("{judged}/{}@{}", compared.len(), shown.join("+"))
        })
        .collect();
    let line = format!("{}\n", connections.join("\t"));
    let file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(file);
    let written = file.and_then(|mut file| file.write_all(line.as_bytes()));
    written.expect("write the statement counts");
}
