#![cfg(target_os = "linux")]

use std::fs::{File, Metadata};
use std::os::fd::AsRawFd;
use std::os::unix::fs::MetadataExt;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{RwLock, mpsc};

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

fn baseline(arch: &str, result: Result<Vec<u32>, descriptors::Refusal>) -> Option<Vec<u32>> {
    match arch {
        "x86" | "x86_64" | "arm" | "aarch64" | "riscv32" | "riscv64" | "powerpc" | "powerpc64"
        | "s390x" | "loongarch64" | "mips" | "mips64" | "sparc" | "sparc64" => {
            Some(result.expect("the table reads on one thread"))
        }
        _ => {
            assert_eq!(result, Err(descriptors::Refusal::Unreadable));
            None
        }
    }
}

fn identity(file: &Metadata) -> (u64, u64, u64) {
    (file.dev(), file.ino(), file.rdev())
}

#[test]
fn an_unknown_architecture_refuses_the_baseline() {
    assert_eq!(
        baseline("m68k", Err(descriptors::Refusal::Unreadable)),
        None
    );
}

#[test]
fn the_table_reads_beside_threads_that_open_and_close() {
    let Some(first) = baseline(std::env::consts::ARCH, descriptors::inherited()) else {
        return;
    };
    let stop = AtomicBool::new(false);
    let opened: [AtomicUsize; OPENERS] = std::array::from_fn(|_| AtomicUsize::new(0));
    let mut refused = 0;
    let mut differing = 0;
    let mut differed = None;
    let release = RwLock::new(());
    let pending = RwLock::new(());
    let (before, after, reads) = std::thread::scope(|scope| {
        let _stop = Stop(&stop);
        let hold = release.write().unwrap();
        let (ready, descriptors) = mpsc::channel();
        for count in &opened {
            let stop = &stop;
            let (release, pending, ready) = (&release, &pending, ready.clone());
            scope.spawn(move || {
                let mut unopened = Some(pending.read().unwrap());
                let file = File::open("/dev/null").unwrap();
                let held = (file.as_raw_fd(), identity(&file.metadata().unwrap()));
                ready.send(held).unwrap();
                drop(ready);
                drop(release.read().unwrap());
                drop(file);
                while !stop.load(Ordering::Relaxed) {
                    drop(File::open("/dev/null").expect("an opener opens /dev/null"));
                    count.fetch_add(1, Ordering::Relaxed);
                    drop(unopened.take());
                }
            });
        }
        drop(ready);
        let held: Vec<_> = descriptors.into_iter().collect();
        assert_eq!(held.len(), OPENERS);
        for (fd, file) in held {
            let entry = std::fs::metadata(format!("/proc/thread-self/fd/{fd}"));
            assert_eq!(entry.as_ref().map(identity).ok(), Some(file));
        }
        assert_eq!(descriptors::inherited().as_ref(), Ok(&first));
        let before = opened.each_ref().map(|count| count.load(Ordering::Relaxed));
        drop(hold);
        let mut reads = 0;
        while reads < READS || pending.try_write().is_err() {
            match descriptors::inherited() {
                Ok(held) if held != first => {
                    differing += 1;
                    differed.get_or_insert(held);
                }
                Ok(_) => {}
                Err(_) => refused += 1,
            }
            reads += 1;
        }
        let after = opened.each_ref().map(|count| count.load(Ordering::Relaxed));
        (before, after, reads)
    });
    assert_eq!(
        (refused, differing),
        (0, 0),
        "of {reads} reads beside {OPENERS} opening threads; first {first:?}, differing {differed:?}"
    );
    assert!(
        (0..OPENERS).all(|opener| after[opener] > before[opener]),
        "each opener opens /dev/null during the reads: {before:?} before them, {after:?} after"
    );
}
