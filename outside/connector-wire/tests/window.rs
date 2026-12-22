//! A kept read whose stated window differs from the window asked, on the in-memory store and the SQLite store.

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{SystemTime, UNIX_EPOCH};

use connector_wire::flaw::Flaw;
use connector_wire::world::{World, asked, at};
use tod_core::ports::record_store::RecordStore;
use tod_core::retention::Retention;
use tod_kernel::Reuse;
use tod_store_sqlite::SqliteStore;

const API: &str = "deploys/api";

fn wall() -> tod_core::records::Timestamp {
    let since = SystemTime::now().duration_since(UNIX_EPOCH);
    at(since.map_or(0, |since| since.as_millis() as u64))
}

fn stores(name: &str) -> [(&'static str, Option<Arc<dyn RecordStore>>); 2] {
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("{name}-{}", wall().as_millis()));
    let store = SqliteStore::create(&dir, Arc::new(wall)).expect("the directory takes a store");
    [("memory", None), ("sqlite", Some(Arc::new(store)))]
}

fn play(
    store: Option<Arc<dyn RecordStore>>,
    flaw: Option<Flaw>,
    rows: &[(u64, &str)],
    steps: &[Step],
) -> Vec<String> {
    let world = World::with(store, flaw, Retention::Durable);
    for (at, body) in rows {
        world.source.write(API, *at, body.as_bytes().to_vec());
    }
    world.clock.store(400_000, Ordering::SeqCst);
    let mut lines = Vec::new();
    for step in steps {
        let before = world.source.queries().len();
        match step {
            Step::Ask(window, reuse) => {
                let told = world
                    .ask(asked(API, *window), 0, *reuse)
                    .expect("the question returns");
                let calls = world.source.queries().len() - before;
                lines.push(format!("ask {window:?} {reuse:?}: {calls} calls"));
                lines.extend(
                    told.readings
                        .into_iter()
                        .map(|reading| format!("  {reading}")),
                );
                lines.extend(
                    told.statement
                        .into_iter()
                        .map(|line| format!("  statement: {line}")),
                );
            }
            Step::Write(at, body) => world.source.write(API, *at, body.as_bytes().to_vec()),
            Step::Stored(name) => {
                let stored = world.stored(name);
                lines.push(format!(
                    "stored {name}: {} | {}",
                    stored[4],
                    stored.last().expect("a last line")
                ));
            }
        }
    }
    lines
}

enum Step {
    Ask(Option<(u64, u64)>, Reuse),
    Write(u64, &'static str),
    Stored(&'static str),
}

fn both(name: &str, flaw: Option<Flaw>, rows: &[(u64, &str)], steps: &[Step]) -> Vec<String> {
    let [memory, sqlite] = stores(name).map(|(_, store)| play(store, flaw, rows, steps));
    assert_eq!(memory, sqlite, "the two stores give the same lines");
    for line in &memory {
        eprintln!("{name} {flaw:?} | {line}");
    }
    memory
}

#[test]
fn a_windowed_read_answered_whole_with_no_window() {
    use Step::{Ask, Stored, Write};
    let rows = [(100, "a;"), (150, "b;"), (250, "c;")];
    let steps = [
        Ask(Some((100, 200)), Reuse::Shared),
        Stored("n1"),
        Ask(None, Reuse::Shared),
        Ask(Some((100, 200)), Reuse::Shared),
        Ask(Some((120, 180)), Reuse::Shared),
        Ask(None, Reuse::Fresh),
        Ask(None, Reuse::Shared),
    ];
    for flaw in [None, Some(Flaw::WholeStatesNoWindow)] {
        both("no-window", flaw, &rows, &steps);
    }
    let rows = [(100, "a;"), (150, "b;")];
    let steps = [
        Ask(Some((100, 200)), Reuse::Shared),
        Stored("n1"),
        Write(250, "c;"),
        Ask(None, Reuse::Shared),
    ];
    for flaw in [None, Some(Flaw::WholeResourceStatesNoWindow)] {
        both("whole-resource", flaw, &rows, &steps);
    }
}

#[test]
fn a_whole_answer_that_states_a_wider_window_than_the_one_asked() {
    use Step::{Ask, Stored};
    let rows = [(30_000, "a;"), (90_000, "b;"), (150_000, "c;")];
    let steps = [
        Ask(Some((70_000, 130_000)), Reuse::Shared),
        Stored("n1"),
        Ask(Some((140_000, 170_000)), Reuse::Shared),
        Ask(Some((60_000, 180_000)), Reuse::Shared),
        Ask(Some((0, 60_000)), Reuse::Shared),
        Ask(None, Reuse::Shared),
    ];
    let wide = [Flaw::WidensLongWindows, Flaw::StatesAWiderWindowThanItRead];
    for flaw in [None].into_iter().chain(wide.map(Some)) {
        both("wider", flaw, &rows, &steps);
    }
}
