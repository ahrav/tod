#![cfg(target_os = "linux")]

use std::fs::File;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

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
    let opened: [AtomicUsize; OPENERS] = std::array::from_fn(|_| AtomicUsize::new(0));
    let mut refused = 0;
    let mut differing = 0;
    let mut differed = None;
    let (before, after) = std::thread::scope(|scope| {
        let _stop = Stop(&stop);
        for count in &opened {
            let stop = &stop;
            scope.spawn(move || {
                while !stop.load(Ordering::Relaxed) {
                    drop(File::open("/dev/null").expect("an opener opens /dev/null"));
                    count.fetch_add(1, Ordering::Relaxed);
                }
            });
        }
        let before = opened.each_ref().map(|count| count.load(Ordering::Relaxed));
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
        let after = opened.each_ref().map(|count| count.load(Ordering::Relaxed));
        (before, after)
    });
    assert_eq!(
        (refused, differing),
        (0, 0),
        "of {READS} reads beside {OPENERS} opening threads; first {first:?}, differing {differed:?}"
    );
    assert!(
        (0..OPENERS).all(|opener| after[opener] > before[opener]),
        "each opener opens /dev/null during the reads: {before:?} before them, {after:?} after"
    );
}
