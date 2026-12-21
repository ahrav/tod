use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use retrieval_wire::gate::shelf::Store;
use retrieval_wire::host::Ports;
use retrieval_wire::live::{Hands, hands, set};
use tod_core::ports::record_store::{Expect, Record, RecordStore, Transaction};
use tod_core::records::Key as RowKey;
use tod_kernel::KernelError;

use super::{LAY, Waits, cursor_on, kind, micros, passed, put, renewal, second_lease, worker_on};

type Act = Box<dyn FnMut() -> (u64, &'static str) + Send>;

/// `touch` returns the version-checked cursor commit's duration in microseconds and its result kind.
pub fn touch(store: &Arc<dyn RecordStore>, key: &RowKey) -> (u64, &'static str) {
    let row = store.get(key).expect("the store reads");
    let row = row.expect("the cursor stands");
    let version = row.version();
    let Record::SourceCursor(mut cursor) = row.into_record() else {
        panic!("a cursor key holds a cursor");
    };
    cursor.stale_after_ms ^= 1;
    let put = Transaction::new().put(Record::SourceCursor(cursor), Expect::Version(version));
    let began = Instant::now();
    let answer = store.commit(put);
    (micros(began), kind(&answer))
}

fn rest(pace: u64, stop: &AtomicBool) {
    let due = Instant::now() + Duration::from_micros(pace);
    while Instant::now() < due && !stop.load(Ordering::SeqCst) {
        if pace < 2_000 {
            std::hint::spin_loop();
        } else {
            let left = due.saturating_duration_since(Instant::now());
            std::thread::sleep(left.min(Duration::from_millis(20)));
        }
    }
}

pub struct Lay {
    pub writers: usize,
    pub by_worker: bool,
    pub seeker: bool,
    pub pace: u64,
    pub period: u64,
    pub seconds: u64,
}

const SEEKER_PACE: u64 = 1_000;

pub const HEAD: &str = "crowd\twriting handles beside the holder\tthe writers\tthe pause between two writes, microseconds\ta renewal is due behind the last grant, microseconds\tseconds\twrites of each writer\twrites\tthe write, microseconds: least\tmedian\t99 in 100\tmost\twrites ended Unavailable\tthe writes' answers, by kind\trenewals made\tthe renewal, microseconds: least\tmedian\t99 in 100\tmost\trenewals ended Unavailable\tthe renewals' answers, by kind\tthe longest time from due to renewed, milliseconds\tthe lease was lost at, milliseconds";

pub fn crowd(root: &std::path::Path, lay: &Lay, ports: &Ports) -> String {
    let made = set(LAY, &Store::Sqlite(root.to_path_buf()), ports);
    let Hands {
        holder,
        peer,
        lease,
        clock,
        ..
    } = hands(&made.gate);
    let (second, _) = second_lease(&made);
    if lay.by_worker || lay.seeker {
        peer.cancel_task(second.task)
            .expect("the second task is cancelled");
    }
    let stop = Arc::new(AtomicBool::new(false));
    let mut acts: Vec<(Act, u64)> = (0..lay.writers)
        .map(|place| -> Act {
            let name = format!("crowd-{place}");
            if lay.by_worker {
                let mut worker = worker_on(&made, &name);
                return Box::new(move || passed(&mut worker));
            }
            let backed = made.gate.backed().expect("a gate over the kernel");
            let store = backed.world().shelf.open();
            if place == 0 && !lay.seeker {
                let second = second.clone();
                return Box::new(move || put(&store, &second));
            }
            let key = RowKey::SourceCursor(cursor_on(&made, &name));
            Box::new(move || touch(&store, &key))
        })
        .map(|act| (act, lay.pace))
        .collect();
    if lay.seeker {
        let mut worker = worker_on(&made, "crowd-seeker");
        acts.push((Box::new(move || passed(&mut worker)), SEEKER_PACE));
    }
    let began = Instant::now();
    let ticker = {
        let stop = Arc::clone(&stop);
        std::thread::spawn(move || {
            let mut told = 0_u64;
            while !stop.load(Ordering::SeqCst) {
                let now = u64::try_from(began.elapsed().as_millis()).unwrap_or(u64::MAX);
                if now > told {
                    clock.advance(now - told);
                    told = now;
                }
                std::thread::sleep(Duration::from_micros(200));
            }
        })
    };
    let period = Duration::from_micros(lay.period);
    let renewer = {
        let stop = Arc::clone(&stop);
        std::thread::spawn(move || {
            let (mut waits, mut lease) = (Waits::default(), lease);
            let (mut due, mut open) = (began + period, false);
            let (mut stretch, mut lost) = (0_u64, None);
            while !stop.load(Ordering::SeqCst) {
                if Instant::now() < due {
                    std::thread::sleep(Duration::from_micros(200));
                    continue;
                }
                let asked = Instant::now();
                let answer = holder.renew(&lease);
                waits.take((micros(asked), renewal(&answer)));
                match answer {
                    Ok(next) => {
                        lease = next;
                        stretch = stretch.max(micros(due));
                        (due, open) = (Instant::now() + period, false);
                    }
                    Err(KernelError::Unavailable | KernelError::Contended) => open = true,
                    Err(_) => {
                        lost = Some(micros(began) / 1_000);
                        break;
                    }
                }
            }
            if open {
                stretch = stretch.max(micros(due));
            }
            (waits, stretch / 1_000, lost)
        })
    };
    let writers: Vec<_> = acts
        .into_iter()
        .map(|(mut act, pace)| {
            let stop = Arc::clone(&stop);
            std::thread::spawn(move || {
                let mut waits = Waits::default();
                while !stop.load(Ordering::SeqCst) {
                    waits.take(act());
                    rest(pace, &stop);
                }
                waits
            })
        })
        .collect();
    std::thread::sleep(Duration::from_secs(lay.seconds));
    stop.store(true, Ordering::SeqCst);
    let mut all = Waits::default();
    let mut each = Vec::new();
    for writer in writers {
        let waits = writer.join().expect("a writing thread ends");
        each.push(waits.all.len().to_string());
        all.merge(waits);
    }
    ticker.join().expect("the clock's thread ends");
    let (mut renewals, stretch, lost) = renewer.join().expect("the renewing thread ends");
    let first = |line: String| line.split('\t').take(7).collect::<Vec<_>>().join("\t");
    let lost = lost.map_or("never".to_owned(), |at| at.to_string());
    let writes = match (lay.by_worker, lay.seeker) {
        (true, _) => "passes",
        (false, true) => "puts+seeker",
        (false, false) => "puts",
    };
    format!(
        "crowd\t{}\t{writes}\t{}\t{}\t{}\t{}\t{}\t{}\t{stretch}\t{lost}",
        lay.writers,
        lay.pace,
        lay.period,
        lay.seconds,
        each.join(" "),
        first(all.line()),
        first(renewals.line()),
    )
}
