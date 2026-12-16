#![cfg(target_os = "linux")]

use std::fs::File;
use std::sync::atomic::{AtomicBool, Ordering};

use tod::descriptors;

const READS: usize = 2_000;
const OPENERS: usize = 4;

/// On return or unwind, `Stop` signals the openers to exit before the scope joins them.
struct Stop<'a>(&'a AtomicBool);

impl Drop for Stop<'_> {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

/// `File::open` sets close-on-exec, so successful `descriptors::inherited()` reads exclude the openers'
/// descriptors.
#[test]
fn the_table_reads_beside_threads_that_open_and_close() {
    let first = descriptors::inherited().expect("the table reads on one thread");
    let stop = AtomicBool::new(false);
    let mut refused = 0;
    let mut differing = 0;
    let mut differed = None;
    std::thread::scope(|scope| {
        let _stop = Stop(&stop);
        for _ in 0..OPENERS {
            scope.spawn(|| {
                while !stop.load(Ordering::Relaxed) {
                    drop(File::open("/dev/null").expect("an opener opens /dev/null"));
                }
            });
        }
        for _ in 0..READS {
            match descriptors::inherited() {
                Ok(held) if held != first => {
                    differing += 1;
                    differed.get_or_insert(held);
                }
                Ok(_) => {}
                Err(_) => refused += 1,
            }
        }
    });
    assert_eq!(
        (refused, differing),
        (0, 0),
        "of {READS} reads beside {OPENERS} opening threads; first {first:?}, differing {differed:?}"
    );
}
