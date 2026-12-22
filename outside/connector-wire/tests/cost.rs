use std::sync::Arc;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use connector_wire::source::Mode;
use connector_wire::world::{World, asked, at};
use tod_core::ports::record_store::RecordStore;
use tod_core::retention::Retention;
use tod_store_sqlite::SqliteStore;

const READS: u32 = 5_000;

fn wall() -> u64 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH);
    since.map_or(0, |since| since.as_millis() as u64)
}

fn timed(name: &str, store: Option<Arc<dyn RecordStore>>) -> Vec<u128> {
    let world = World::with(store, None, Retention::Durable);
    world.source.write("deploys/api", 100, b"a;".to_vec());
    world.source.set(Mode::Cut);
    let read = asked("deploys/api", Some((100, 200)));
    let mut rounds = Vec::new();
    for _ in 0..7 {
        let began = Instant::now();
        for _ in 0..READS {
            let told = world.read(&read).expect("a source read in part");
            assert!(told.starts_with("answered Part(Unstated)"), "{told}");
        }
        rounds.push(began.elapsed().as_nanos() / u128::from(READS));
    }
    rounds.sort_unstable();
    eprintln!("cost {name}: ns a source read in part, seven rounds of {READS}: {rounds:?}");
    rounds
}

#[test]
fn a_source_read_that_keeps_nothing_costs_the_gets_of_its_checks() {
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("cost-{}", wall()));
    let clock = || at(wall());
    let store = SqliteStore::create(&dir, Arc::new(clock)).expect("the directory takes a store");
    let sqlite = timed("sqlite", Some(Arc::new(store)));
    let memory = timed("memory", None);
    assert!(sqlite[3] > 0 && memory[3] > 0);
}
