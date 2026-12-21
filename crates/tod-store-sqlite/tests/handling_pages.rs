mod scratch;

use std::fs;
use std::path::Path;
use std::sync::Arc;

use tod_core::ports::intake::COMMIT_BOUND;
use tod_core::ports::record_store::{Expect, Record, RecordStore, Transaction};
use tod_core::records::{
    CompartmentId, ContentHash, DeliveryId, DeliveryKey, Event, EventId, EventKind, EventStatus,
    ScopeId, SourceId, Timestamp,
};
use tod_store_sqlite::{FILE_NAME, HostClock, SqliteStore};

use crate::scratch::Scratch;

const AT: u64 = 1_700_000_000_000;
const ROUNDS: u64 = 8;
const LOG_HEADER: u64 = 32;
const FRAME: u64 = 24 + 4_096;
const COPIED_AT: u64 = 1_000;

fn fixed() -> HostClock {
    Arc::new(|| Timestamp::from_millis(AT))
}

/// SplitMix64.
struct Draws(u64);

impl Draws {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
}

/// Pending events of one source. Each new chunk sorts after the preceding chunk by event id.
struct Events {
    count: u64,
    draws: Draws,
    source: SourceId,
    scope: ScopeId,
}

impl Events {
    fn new() -> Self {
        let scope = ScopeId::mint(Timestamp::from_millis(AT), 1).expect("a scope id");
        let source = SourceId::new("source-a").expect("a source");
        Self {
            count: 0,
            draws: Draws(7),
            source,
            scope,
        }
    }

    fn chunk(&mut self) -> Vec<Event> {
        (0..COMMIT_BOUND).map(|_| self.event()).collect()
    }

    fn event(&mut self) -> Event {
        self.count += 1;
        let n = self.count;
        let id = EventId::mint(Timestamp::from_millis(AT + n), u128::from(n)).expect("an event id");
        let key = format!("{:016x}{n:016x}", self.draws.next());
        let key = DeliveryKey::new(&key).expect("a delivery key");
        let delivery = DeliveryId::new(self.source.clone(), key);
        let kind = EventKind::new("report").expect("a valid label");
        let hash = ContentHash::of(&n.to_le_bytes());
        let compartment = CompartmentId::of(self.scope);
        let at = Timestamp::from_millis(AT);
        let mut event = Event::new(id, delivery, kind, hash, self.scope, compartment, at);
        event.status = EventStatus::Pending;
        event
    }
}

fn commit(store: &SqliteStore, events: Vec<Event>, expect: Expect) {
    let transaction = events
        .into_iter()
        .fold(Transaction::new(), |transaction, event| {
            transaction.put(Record::Event(event), expect)
        });
    store.commit(transaction).expect("the commit lands");
}

fn frames(log: &Path) -> u64 {
    let length = fs::metadata(log).expect("the store's log stands").len();
    if length == 0 {
        return 0;
    }
    let body = length
        .checked_sub(LOG_HEADER)
        .expect("a log holds its header");
    assert_eq!(
        body % FRAME,
        0,
        "the log holds whole frames of 4,096-byte pages"
    );
    body / FRAME
}

/// Below `COPIED_AT`, the log retains every appended frame, so its growth measures the frames each handling
/// commit adds.
fn handling_frames(stored: u64) -> u64 {
    let chunk = u64::try_from(COMMIT_BOUND).expect("a chunk size");
    assert_eq!(stored % chunk, 0, "the fill puts whole chunks");
    let parent = Path::new(env!("CARGO_TARGET_TMPDIR"));
    let mut case = Scratch::new(parent, &format!("handling-pages-{stored}"));
    let dir = case.store("store");
    let mut events = Events::new();
    let store = SqliteStore::create(&dir, fixed()).expect("create");
    for _ in 0..stored / chunk {
        commit(&store, events.chunk(), Expect::Absent);
    }
    drop(store);
    let store = SqliteStore::open(&dir, fixed()).expect("open");
    let log = dir.join(format!("{FILE_NAME}-wal"));
    assert_eq!(frames(&log), 0, "the open leaves the log empty");
    let mut sum = 0;
    for _ in 0..ROUNDS {
        let taken = events.chunk();
        commit(&store, taken.clone(), Expect::Absent);
        let before = frames(&log);
        let handled = taken.into_iter().map(|mut event| {
            event.status = EventStatus::Handled;
            event
        });
        commit(&store, handled.collect(), Expect::Version(1));
        let after = frames(&log);
        assert!(
            after > before,
            "a handling commit adds a frame: {before} then {after}"
        );
        sum += after - before;
    }
    let held = frames(&log);
    assert!(
        held < COPIED_AT,
        "the log holds {held} frames, below {COPIED_AT}"
    );
    assert!(sum >= ROUNDS, "each handling commit adds a frame: {sum}");
    drop(store);
    case.remove();
    sum
}

/// A chunk whose entries start a new leaf of `record_pending_source` adds four frames to its handling commit.
fn sorted_handling_frames(stored: u64) -> [u64; 3] {
    const EDGE: u64 = 4 * ROUNDS;
    let chunk = u64::try_from(COMMIT_BOUND).expect("a chunk size");
    let mut sums = [0, 1, 2].map(|chunks| handling_frames(stored + chunks * chunk));
    println!("handling frames behind {stored} stored events and one and two chunks more: {sums:?}");
    sums.sort_unstable();
    let [low, middle, high] = sums;
    assert_eq!(
        low, middle,
        "the two smaller sums behind {stored} stored events"
    );
    assert!(
        high == middle || high == middle + EDGE,
        "the largest sum behind {stored} stored events equals the others or stands {EDGE} frames above: {sums:?}"
    );
    sums
}

#[test]
fn the_commit_that_handles_a_chunk_s_events_writes_as_many_pages_behind_ten_times_the_events() {
    let (few, more) = (
        sorted_handling_frames(1_920),
        sorted_handling_frames(19_200),
    );
    println!(
        "sorted handling frames from 1,920 and from 19,200 stored events: {few:?} and {more:?}"
    );
    assert_eq!(
        few[0], more[0],
        "as many frames behind ten times the events"
    );
}

#[test]
#[ignore = "fills 6,400 commits, about a minute in a debug build; run it by name for the line a pull request states"]
fn the_commit_that_handles_a_chunk_s_events_writes_as_many_pages_behind_a_hundred_times_the_events()
{
    let (few, more) = (handling_frames(1_920), handling_frames(192_000));
    println!("handling frames behind 1,920 and 192,000 stored events: {few} and {more}");
    assert_eq!(
        few, more,
        "as many frames behind a hundred times the events"
    );
}
