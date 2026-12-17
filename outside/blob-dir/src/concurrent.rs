//! Concurrent calls on one store: several threads put and get the same long blob of one compartment at
//! the same time, round by round.

use std::sync::Barrier;
use std::thread;

use tod_core::ports::blob_store::BlobStore;
use tod_core::records::ContentHash;

use crate::sequence::universe;

/// The most gets a thread runs in one round while the blob is absent.
const TRIES: usize = 1_000_000;

/// Runs `threads` threads of `rounds` rounds over `store`. Each round has a blob of its own, of about
/// 100,000 bytes, and the threads start the round together. Every second thread puts the blob and gets it
/// once. Each other thread gets it until an answer holds bytes or an error, up to `TRIES` times. The
/// result holds one line for each put that answered another value than the blob's hash, each get behind a
/// thread's own put that answered another value than the blob's bytes, and each other get that answered
/// another value than none or the blob's bytes.
///
/// # Panics
///
/// Where a thread of the run panics.
pub fn hammer(store: &dyn BlobStore, threads: usize, rounds: usize) -> Vec<String> {
    let compartment = universe()[1];
    let start = &Barrier::new(threads);
    thread::scope(|scope| {
        let runs: Vec<_> = (0..threads)
            .map(|thread| {
                scope.spawn(move || {
                    let mut wrong = Vec::new();
                    for round in 0..rounds {
                        let blob = vec![round.to_le_bytes()[0]; 100_000 + round];
                        let hash = ContentHash::of(&blob);
                        let at = format!("thread {thread} round {round}");
                        let puts = (thread + round) % 2 == 0;
                        start.wait();
                        if puts {
                            let answer = store.put(compartment, &blob);
                            if answer != Ok(hash) {
                                wrong.push(format!("{at}: put answered {answer:?}"));
                            }
                        }
                        for _ in 0..if puts { 1 } else { TRIES } {
                            match store.get(compartment, &hash) {
                                Ok(None) if puts => {
                                    wrong.push(format!("{at}: get behind the put answered none"));
                                }
                                Ok(None) => continue,
                                Ok(Some(bytes)) if bytes == blob => {}
                                Ok(Some(bytes)) => {
                                    let len = bytes.len();
                                    wrong.push(format!("{at}: get answered {len} other bytes"));
                                }
                                Err(error) => wrong.push(format!("{at}: get answered {error}")),
                            }
                            break;
                        }
                    }
                    wrong
                })
            })
            .collect();
        runs.into_iter()
            .flat_map(|run| run.join().expect("a thread of the run"))
            .collect()
    })
}
