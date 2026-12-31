use std::fs::File;
use std::io::Write;
use std::sync::Weak;

use tod_core::ports::clock::Clock;
use tod_core::records::Timestamp;

use super::{Appending, BUFFERS, Bytes, DEADLINE, Stepped, marks, seen, stands};

impl Clock for Stepped {
    fn now(&self) -> Timestamp {
        let mut readings = self.readings.lock().expect("no reading behind a panic");
        let count = marks(&self.home).len();
        if count > readings.marks {
            readings.marks = count;
            readings.since_the_mark.clear();
        }
        let step = match self.behind_a_mark.get(readings.since_the_mark.len()) {
            Some(step) if count > 0 => step.expect("the case's clock breaks"),
            _ => 1,
        };
        readings.last = readings.last.wrapping_add(step);
        let now = readings.last;
        readings.since_the_mark.push(now);
        Timestamp::from_millis(now)
    }
}

impl Clock for Appending {
    fn now(&self) -> Timestamp {
        *self.readings.lock().expect("no panic under the lock") += 1;
        let listed = BUFFERS.with_borrow(Vec::clone);
        let mut taken = self.taken.lock().expect("no panic under the lock");
        if listed.len() == 3 && taken.is_empty() {
            let len = |buffer: &Bytes| {
                buffer
                    .lock()
                    .expect("no panic under the lock")
                    .as_ref()
                    .expect("the attempt's buffer")
                    .len()
            };
            let own = |buffer: &Weak<Bytes>| buffer.upgrade().expect("the attempt's own");
            let held: Vec<_> = listed.iter().map(own).collect();
            seen(|| len(&held[1]) == 7 && len(&held[2]) == 16_385);
            taken.extend(held.into_iter().map(|buffer| {
                let read = len(&buffer);
                (buffer, read)
            }));
            drop(taken);
            assert!(!self.panics, "the case's clock breaks");
            if let Some((hold, home)) = &self.ends {
                let mut hold: &File = hold;
                hold.write_all(b"\n").expect("the hold takes a line");
                let pid = marks(home).remove(0);
                seen(|| !stands(&pid));
                return Timestamp::from_millis(1_000);
            }
        }
        let past = if listed.is_empty() { 0 } else { DEADLINE };
        Timestamp::from_millis(1_000 + past)
    }
}
