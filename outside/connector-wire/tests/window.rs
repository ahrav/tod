//! A kept read whose stated window differs from the window asked, on the in-memory store and the SQLite store.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use connector_wire::connector::SourceConnector;
use connector_wire::flaw::Flaw;
use connector_wire::source::{Mode, Source};
use connector_wire::world::{World, asked, at};
use tod_core::ports::connector::{Answer, Connector, Cover, Read, Window};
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
    class: Retention,
    flaw: Option<Flaw>,
    rows: &[(u64, &str)],
    steps: &[Step],
) -> Vec<String> {
    played(&World::with(store, flaw, class), rows, steps)
}

fn played(world: &World, rows: &[(u64, &str)], steps: &[Step]) -> Vec<String> {
    for (at, body) in rows {
        world.source.write(API, *at, body.as_bytes().to_vec());
    }
    world.clock.store(400_000, Ordering::SeqCst);
    let mut lines = Vec::new();
    let mut allowance = 0;
    for step in steps {
        let before = world.source.queries().len();
        match step {
            Step::Ask(window, reuse) => {
                let told = world
                    .ask(asked(API, *window), allowance, *reuse)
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
            Step::Allow(millis) => allowance = *millis,
            Step::Cut => world.source.set(Mode::Cut),
            Step::Lag => world.source.set(Mode::Lagging),
            Step::Write(at, body) => world.source.write(API, *at, body.as_bytes().to_vec()),
            Step::Stored(name) => {
                let stored = world.stored(name);
                let (window, last) = match (stored.get(4), stored.last()) {
                    (Some(window), Some(last)) => (window.as_str(), last.as_str()),
                    _ => ("not kept", "not kept"),
                };
                lines.push(format!("stored {name}: {window} | {last}"));
            }
        }
    }
    lines
}

enum Step {
    Ask(Option<(u64, u64)>, Reuse),
    Allow(u64),
    Cut,
    Lag,
    Write(u64, &'static str),
    Stored(&'static str),
}

fn both(name: &str, flaw: Option<Flaw>, rows: &[(u64, &str)], steps: &[Step]) -> Vec<String> {
    both_in(name, Retention::Durable, flaw, rows, steps)
}

fn both_in(
    name: &str,
    class: Retention,
    flaw: Option<Flaw>,
    rows: &[(u64, &str)],
    steps: &[Step],
) -> Vec<String> {
    let [memory, sqlite] = stores(name).map(|(_, store)| play(store, class, flaw, rows, steps));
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
        let lines = both("no-window", flaw, &rows, &steps);
        let wanted: &[&str] = match flaw {
            None => &[
                "stored n1: window 100 200 | a;b;",
                "ask None Shared: 1 calls",
                "  statement: read telemetry n2 - -",
                "ask Some((120, 180)) Shared: 0 calls",
                "  statement: reused telemetry n1 120 180",
            ],
            Some(_) => &[
                "  statement: read telemetry n1 100 200",
                "stored n1: window none | a;b;",
                "ask None Shared: 0 calls",
                "  reused n1 window=none observed=400000 revision=w3 bytes=\"a;b;\"",
                "  statement: reused telemetry n1 - -",
                "ask Some((120, 180)) Shared: 1 calls",
                "  statement: read telemetry n3 120 180",
            ],
        };
        holds(&lines, wanted);
    }
    let rows = [(100, "a;"), (150, "b;")];
    let steps = [
        Ask(Some((100, 200)), Reuse::Shared),
        Stored("n1"),
        Write(250, "c;"),
        Ask(None, Reuse::Shared),
    ];
    for flaw in [None, Some(Flaw::WholeResourceStatesNoWindow)] {
        let lines = both("whole-resource", flaw, &rows, &steps);
        let wanted: &[&str] = match flaw {
            None => &[
                "ask None Shared: 1 calls",
                "  statement: read telemetry n2 - -",
                "  statement: changed telemetry n1",
            ],
            Some(_) => &[
                "stored n1: window none | a;b;",
                "ask None Shared: 0 calls",
                "  reused n1 window=none observed=400000 revision=w2 bytes=\"a;b;\"",
                "  statement: reused telemetry n1 - -",
            ],
        };
        holds(&lines, wanted);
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
        let lines = both("wider", flaw, &rows, &steps);
        let wanted: &[&str] = match flaw {
            None => &[
                "stored n1: window 70000 130000 | b;",
                "ask Some((140000, 170000)) Shared: 1 calls",
                "ask Some((60000, 180000)) Shared: 3 calls",
            ],
            Some(Flaw::WidensLongWindows) => &[
                "  statement: read telemetry n1 70000 130000",
                "stored n1: window 60000 180000 | b;c;",
                "ask Some((140000, 170000)) Shared: 0 calls",
                "  statement: reused telemetry n1 140000 170000",
                "ask Some((60000, 180000)) Shared: 0 calls",
            ],
            Some(_) => &[
                "  statement: read telemetry n1 70000 130000",
                "stored n1: window 60000 180000 | b;",
                "ask Some((140000, 170000)) Shared: 0 calls",
                "  reused n1 window=60000..180000 observed=400000 revision=w3 bytes=\"b;\"",
                "  statement: reused telemetry n1 140000 170000",
                "  statement: reused telemetry n1 60000 180000",
            ],
        };
        holds(&lines, wanted);
    }
}

#[test]
fn a_question_with_no_window_takes_the_newest_kept_answer_that_states_none() {
    use Step::Ask;
    let rows = [(100, "a;"), (150, "b;"), (250, "c;")];
    let steps = [
        Ask(Some((100, 200)), Reuse::Shared),
        Ask(Some((120, 180)), Reuse::Shared),
        Ask(None, Reuse::Shared),
    ];
    let lines = both("newest", Some(Flaw::WholeStatesNoWindow), &rows, &steps);
    let wanted = [
        "ask None Shared: 0 calls",
        "  reused n2 window=none observed=400000 revision=w3 bytes=\"b;\"",
        "  statement: reused telemetry n2 - -",
    ];
    holds(&lines, &wanted);
}

/// Setting `CONNECTOR_WIRE_ROWS` bypasses both the expected-line checks in `holds` and the nine-call assertion.
fn rows_alone() -> bool {
    std::env::var_os("CONNECTOR_WIRE_ROWS").is_some()
}

fn holds(lines: &[String], wanted: &[&str]) {
    if rows_alone() {
        return;
    }
    for line in wanted {
        assert!(
            lines.iter().any(|held| held == line),
            "no line reads: {line}"
        );
    }
}

#[test]
fn a_whole_answer_that_states_the_span_of_its_rows() {
    use Step::{Ask, Stored};
    let rows = [(100, "a;"), (150, "b;"), (250, "c;")];
    let steps = [
        Ask(Some((50, 400)), Reuse::Shared),
        Stored("n1"),
        Ask(Some((50, 400)), Reuse::Shared),
        Ask(Some((120, 200)), Reuse::Shared),
    ];
    let lines = both(
        "narrower",
        Some(Flaw::StatesTheSpanOfItsRows),
        &rows,
        &steps,
    );
    let wanted = [
        "  statement: read telemetry n1 50 400",
        "stored n1: window 100 251 | a;b;c;",
        "ask Some((50, 400)) Shared: 2 calls",
        "  statement: reused telemetry n1 100 251",
        "ask Some((120, 200)) Shared: 0 calls",
    ];
    holds(&lines, &wanted);
}

#[test]
fn an_allowance_cuts_a_kept_answer_ahead_of_its_observation_time() {
    use Step::{Allow, Ask};
    let rows = [(30_000, "a;"), (90_000, "b;"), (150_000, "c;")];
    let steps = [
        Ask(Some((70_000, 130_000)), Reuse::Shared),
        Allow(300_000),
        Ask(Some((70_000, 130_000)), Reuse::Shared),
        Allow(400_000),
        Ask(Some((70_000, 130_000)), Reuse::Shared),
    ];
    for flaw in [None, Some(Flaw::StatesAWiderWindowThanItRead)] {
        let lines = both("allowance", flaw, &rows, &steps);
        let wanted = [
            "  statement: reused telemetry n1 70000 100000",
            "  statement: read telemetry n2 100000 130000",
            "  statement: read telemetry n3 70000 130000",
        ];
        holds(&lines, &wanted);
    }
}

#[test]
fn eight_windowed_reads_that_state_no_window_fill_the_positions() {
    use Step::Ask;
    let rows = [(100, "a;"), (150, "b;"), (250, "c;")];
    let steps: Vec<Step> = (0..9)
        .map(|_| Ask(Some((100, 200)), Reuse::Shared))
        .collect();
    let lines = both("bound", Some(Flaw::WholeStatesNoWindow), &rows, &steps);
    let wanted = [
        "  statement: read telemetry n8 100 200",
        "  statement: read telemetry - 100 200",
    ];
    holds(&lines, &wanted);
    let calls = lines.iter().filter(|line| line.ends_with(": 1 calls"));
    assert!(
        rows_alone() || calls.count() == 9,
        "each of the nine questions calls"
    );
}

#[test]
fn a_reference_only_read_keeps_its_notice_under_the_stated_window() {
    use Step::{Ask, Stored};
    let class = Retention::ReferenceOnly;
    let steps = [Ask(Some((100, 200)), Reuse::Shared), Stored("n1")];
    let rows = [(100, "a;"), (150, "b;"), (250, "c;")];
    let flaw = Some(Flaw::WholeStatesNoWindow);
    let lines = both_in("notice", class, flaw, &rows, &steps);
    let wanted = [
        "  statement: read telemetry n1 100 200",
        "  statement: unchecked telemetry withheld",
        "stored n1: window none | revision 2 w3",
    ];
    holds(&lines, &wanted);
    let steps = [Ask(Some((70_000, 130_000)), Reuse::Shared), Stored("n1")];
    let rows = [(30_000, "a;"), (90_000, "b;"), (150_000, "c;")];
    let flaw = Some(Flaw::StatesAWiderWindowThanItRead);
    let lines = both_in("notice", class, flaw, &rows, &steps);
    let wanted = [
        "  statement: read telemetry n1 70000 130000",
        "  statement: unchecked telemetry withheld",
        "stored n1: window 60000 180000 | revision 2 w3",
    ];
    holds(&lines, &wanted);
}

#[test]
fn a_moved_window_a_part_outside_the_window_asked_and_a_transient_read() {
    use Step::{Allow, Ask, Cut, Stored};
    let wide = [(30_000, "a;"), (90_000, "b;"), (150_000, "c;")];
    let long = Some((70_000, 130_000));
    let steps = [
        Ask(long, Reuse::Shared),
        Stored("n1"),
        Ask(long, Reuse::Shared),
    ];
    let lines = both("moved", Some(Flaw::MovesLongWindows), &wide, &steps);
    let wanted = [
        "  statement: read telemetry n1 70000 130000",
        "stored n1: window 71000 131000 | b;",
        "  statement: reused telemetry n1 71000 130000",
        "  statement: read telemetry n2 70000 71000",
    ];
    holds(&lines, &wanted);
    let steps = [Cut, Ask(long, Reuse::Shared)];
    let flaw = Some(Flaw::PartReachesOutsideTheWindowAsked);
    let lines = both("part", flaw, &wide, &steps);
    let wanted = [
        "  answered Part(Unstated) window=69000..100000 observed=400000 revision=w3 kept=- bytes=\"b;\"",
        "  statement: read telemetry - 70000 130000",
        "  statement: unchecked telemetry part",
    ];
    holds(&lines, &wanted);
    let class = Retention::Transient;
    let flaw = Some(Flaw::StatesAWiderWindowThanItRead);
    let lines = both_in("transient", class, flaw, &wide, &[Ask(long, Reuse::Shared)]);
    let wanted = [
        "  statement: read telemetry - 70000 130000",
        "  statement: unchecked telemetry withheld",
    ];
    holds(&lines, &wanted);
    let rows = [(100, "a;"), (150, "b;"), (250, "c;")];
    let steps = [
        Ask(Some((100, 200)), Reuse::Shared),
        Allow(399_850),
        Ask(Some((100, 200)), Reuse::Shared),
    ];
    let lines = both("cut", Some(Flaw::WholeStatesNoWindow), &rows, &steps);
    holds(&lines, &["  statement: read telemetry n2 100 200"]);
}

#[test]
fn a_lagging_whole_answer_with_a_wider_window_and_a_part_inside_the_window_asked() {
    use Step::{Ask, Cut, Lag};
    let wide = [(30_000, "a;"), (90_000, "b;"), (150_000, "c;")];
    let long = Some((70_000, 130_000));
    let flaw = Some(Flaw::StatesAWiderWindowThanItRead);
    let lines = both("lagging", flaw, &wide, &[Lag, Ask(long, Reuse::Shared)]);
    let wanted = [
        "  statement: read telemetry - 70000 130000",
        "  statement: unchecked telemetry stale",
    ];
    holds(&lines, &wanted);
    let steps = [Cut, Ask(long, Reuse::Shared), Ask(long, Reuse::Shared)];
    let lines = both("inside", None, &wide, &steps);
    let wanted = [
        "  statement: read telemetry - 70000 130000",
        "  statement: unchecked telemetry part",
    ];
    holds(&lines, &wanted);
}

struct Spanned {
    inner: SourceConnector,
}

impl Connector for Spanned {
    fn read(&self, read: &Read) -> Answer {
        let answer = self.inner.read(read);
        let (Cover::Whole(freshness), Some(content), None) =
            (answer.cover(), answer.content(), read.window)
        else {
            return answer;
        };
        let (reference, revision) = (answer.reference().clone(), answer.revision().cloned());
        let window = Window::new(at(100), at(251));
        let observed = answer.observed();
        Answer::whole(
            reference,
            observed,
            freshness,
            window,
            revision,
            content.clone(),
        )
    }
}

#[test]
fn a_read_with_no_window_whose_answer_states_a_window() {
    use Step::{Ask, Stored};
    let rows = [(100, "a;"), (150, "b;"), (250, "c;")];
    let steps = [
        Ask(None, Reuse::Shared),
        Stored("n1"),
        Ask(None, Reuse::Shared),
        Ask(Some((100, 200)), Reuse::Shared),
        Ask(Some((50, 400)), Reuse::Shared),
    ];
    let [memory, sqlite] = stores("spanned").map(|(_, store)| {
        let (source, clock) = (Arc::new(Source::default()), Arc::new(AtomicU64::new(0)));
        let inner = SourceConnector::new(source.clone(), clock.clone(), None);
        let connector = Arc::new(Spanned { inner });
        let world = World::around(store, source, clock, connector, Retention::Durable);
        played(&world, &rows, &steps)
    });
    assert_eq!(memory, sqlite, "the two stores give the same lines");
    for line in &memory {
        eprintln!("spanned None | {line}");
    }
    let wanted = [
        "  statement: read telemetry n1 - -",
        "stored n1: window 100 251 | a;b;c;",
    ];
    holds(&memory, &wanted);
}
