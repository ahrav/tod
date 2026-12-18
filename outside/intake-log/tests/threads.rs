//! A producer thread pushes through its own handle while two reader threads read and acknowledge through one
//! other handle. Each reader receives a run of deliveries in push order from the position it holds, and
//! together the readers receive every delivery.

use std::sync::Mutex;
use std::thread;

use intake_log::scratch::Scratch;
use intake_log::{Durability, IntakeLog};
use tod_core::ports::intake::{Arrival, Intake};
use tod_core::records::{DeliveryKey, EventKind, Position, SourceId};

const PUSHES: u64 = 3_000;

fn numbered(n: u64) -> Arrival {
    Arrival::new(
        DeliveryKey::new(&format!("n-{n}")).expect("a valid key"),
        EventKind::new("threads").expect("a valid label"),
        Vec::new(),
        n.to_le_bytes().to_vec(),
    )
}

fn number(arrival: &Arrival) -> u64 {
    u64::from_le_bytes(arrival.payload().try_into().expect("eight bytes"))
}

#[test]
fn readers_receive_every_delivery_in_order_beside_a_producer() {
    let scratch = Scratch::new("threads");
    let producer = IntakeLog::create(&scratch.log(), 0, Durability::Unsynced).expect("a new log");
    let reader = producer.handle().expect("a further handle");
    let source = SourceId::new("threads").expect("a valid source");
    let seen = Mutex::new(vec![0_u32; PUSHES as usize + 1]);
    thread::scope(|scope| {
        scope.spawn(|| {
            for n in 1..=PUSHES {
                let position = producer.push(&source, numbered(n)).expect("push answers");
                assert_eq!(position.get(), n, "the n-th push takes the n-th position");
            }
        });
        for max in [7, 30] {
            let (reader, source, seen) = (&reader, &source, &seen);
            scope.spawn(move || {
                let mut at = Position::START;
                loop {
                    let batch = reader.read(source, at, max).expect("read answers");
                    assert!(
                        batch.arrivals().len() <= max,
                        "a read returns at most max deliveries"
                    );
                    let end = batch.position().get();
                    let first = end - batch.arrivals().len() as u64 + 1;
                    for (arrival, expected) in batch.arrivals().iter().zip(first..) {
                        assert_eq!(
                            number(arrival),
                            expected,
                            "a batch holds a run in push order"
                        );
                        seen.lock().expect("the counts")[expected as usize] += 1;
                    }
                    assert!(
                        end >= at.get(),
                        "a read reaches no position below its start"
                    );
                    at = batch.position();
                    reader.ack(source, at).expect("ack answers");
                    if end == PUSHES {
                        return;
                    }
                }
            });
        }
    });
    let seen = seen.into_inner().expect("the counts");
    assert!(
        seen[1..].iter().all(|count| *count >= 1),
        "the readers together received every delivery"
    );
    let drained = reader
        .read(&source, Position::START, 4)
        .expect("read answers");
    assert!(
        drained.arrivals().is_empty(),
        "every delivery is acknowledged"
    );
    assert_eq!(
        drained.position().get(),
        PUSHES,
        "the acknowledged position is the last delivery's"
    );
}
