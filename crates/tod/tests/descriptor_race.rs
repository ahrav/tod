#![cfg(target_os = "linux")]

use std::fs::File;
use std::sync::atomic::{AtomicBool, Ordering};

use tod::descriptors;

const READS: usize = 2_000;
const OPENERS: usize = 4;

/// `File::open` sets close-on-exec, so successful `descriptors::inherited()` reads exclude the openers'
/// descriptors.
#[test]
#[ignore = "fails on a tree whose read refuses beside another thread's open and close"]
fn the_table_reads_beside_threads_that_open_and_close() {
    let first = descriptors::inherited().expect("the table reads on one thread");
    let stop = AtomicBool::new(false);
    let mut refused = 0;
    let mut differing = 0;
    std::thread::scope(|scope| {
        for _ in 0..OPENERS {
            scope.spawn(|| {
                while !stop.load(Ordering::Relaxed) {
                    drop(File::open("/dev/null"));
                }
            });
        }
        for _ in 0..READS {
            match descriptors::inherited() {
                Ok(held) => differing += usize::from(held != first),
                Err(_) => refused += 1,
            }
        }
        stop.store(true, Ordering::Relaxed);
    });
    assert_eq!(
        (refused, differing),
        (0, 0),
        "of {READS} reads beside {OPENERS} opening threads"
    );
}
