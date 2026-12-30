#![cfg(target_os = "linux")]

use std::cell::RefCell;
use std::fs::File;

use tod_host_os::cache::sync_range;

thread_local! {
    static RANGES: RefCell<Vec<(i64, i64, u32)>> = const { RefCell::new(Vec::new()) };
}

// SAFETY: the signature equals the C prototype of `sync_file_range`. The definition replaces the system's call for this
// test binary alone, whose assertions read the recorded calls. A case that needs real writeback belongs in another
// test target.
#[unsafe(export_name = "sync_file_range")]
extern "C" fn recorded(_: libc::c_int, at: i64, length: i64, flags: libc::c_uint) -> libc::c_int {
    RANGES.with_borrow_mut(|ranges| ranges.push((at, length, flags)));
    0
}

#[test]
fn sync_range_hands_the_system_its_offset_its_length_and_the_three_flags_in_one_call() {
    let file = File::open(".").expect("a descriptor");
    let answer = sync_range(&file, 256 << 10, 512 << 10);
    assert_eq!(answer.ok(), Some(()));
    assert_eq!(RANGES.take(), [(256 << 10, 512 << 10, 7)]);
}
