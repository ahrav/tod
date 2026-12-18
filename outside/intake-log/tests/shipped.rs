//! The shipped spool adapter under the further cases, the cases of the open points and the seeded comparison
//! with the in-memory adapter.

use std::collections::BTreeMap;
use std::fs;
use std::panic::{self, AssertUnwindSafe};
use std::path::PathBuf;

use intake_log::compare::{Duty, Handle, Subject, run_over};
use intake_log::scratch::Scratch;
use intake_log::{MAX_PAYLOAD, MAX_SUBJECTS, further, open};
use tod_core::port_error::{PortError, PortErrorKind};
use tod_core::ports::intake::{Arrival, Intake, conformance};
use tod_core::records::{Position, SourceId, Timestamp};
use tod_intake_spool::IntakeSpool;

const NOW: u64 = 1_790_000_000_000;

struct Spool(IntakeSpool);

impl Handle for Spool {
    fn intake(&self) -> &dyn Intake {
        &self.0
    }

    fn push(&self, source: &SourceId, arrival: Arrival) -> Result<Position, PortError> {
        self.0.append(source, &arrival)
    }

    fn acked(&self, source: &SourceId) -> Result<Position, PortError> {
        self.0.acked(source)
    }

    fn fail_next_reads(&self, _: &SourceId, _: u64) {}
}

/// `Spools` makes one spool directory for each sequence.
struct Spools {
    scratch: Scratch,
    made: u64,
    dir: PathBuf,
    /// Whether the comparison takes the spool's base where the in-memory adapter answers the start.
    lenient: bool,
}

impl Spools {
    fn new(label: &str, lenient: bool) -> Self {
        Self {
            scratch: Scratch::new(label),
            made: 0,
            dir: PathBuf::new(),
            lenient,
        }
    }
}

impl Subject for Spools {
    fn create(&mut self) -> u64 {
        self.made += 1;
        self.dir = self.scratch.path().join(format!("spool-{}", self.made));
        drop(IntakeSpool::create(&self.dir, Timestamp::from_millis(NOW)).expect("a new spool"));
        NOW << 20
    }

    fn open(&self) -> Box<dyn Handle> {
        Box::new(Spool(IntakeSpool::open(&self.dir).expect("the spool")))
    }

    fn remove(&mut self) {
        fs::remove_dir_all(&self.dir).expect("the sequence's spool");
    }

    fn fails(&self) -> bool {
        false
    }

    fn base_is_start(&self) -> bool {
        self.lenient
    }
}

fn caught(cases: impl FnOnce()) -> Option<String> {
    let payload = panic::catch_unwind(AssertUnwindSafe(cases)).err()?;
    let message = payload
        .downcast_ref::<String>()
        .map(String::as_str)
        .or_else(|| payload.downcast_ref::<&str>().copied())
        .unwrap_or("a panic with no message");
    let first = message.lines().next().unwrap_or_default();
    let first = first.trim_start_matches("assertion `left == right` failed: ");
    Some(first.chars().take(160).collect())
}

type Case = fn(&dyn Intake, &dyn Fn(&SourceId, Arrival), u64);

const CASES: [(&str, Case); 10] = [
    ("conformance", conformance),
    (
        "a_long_source_reads_in_order",
        further::a_long_source_reads_in_order,
    ),
    (
        "arrivals_read_back_as_pushed",
        further::arrivals_read_back_as_pushed,
    ),
    (
        "sources_are_told_by_their_whole_names",
        further::sources_are_told_by_their_whole_names,
    ),
    (
        "a_drained_source_numbers_on",
        further::a_drained_source_numbers_on,
    ),
    (
        "a_read_past_the_end_is_refused_and_changes_nothing",
        further::a_read_past_the_end_is_refused_and_changes_nothing,
    ),
    (
        "an_ack_at_the_start_keeps_the_acknowledgement",
        further::an_ack_at_the_start_keeps_the_acknowledgement,
    ),
    (
        "a_source_with_no_push_reads_empty_at_the_start",
        open::a_source_with_no_push_reads_empty_at_the_start,
    ),
    (
        "a_repeated_key_is_a_delivery_of_its_own",
        open::a_repeated_key_is_a_delivery_of_its_own,
    ),
    (
        "an_ack_past_the_last_delivery_is_kept_as_given",
        open::an_ack_past_the_last_delivery_is_kept_as_given,
    ),
];

/// Each case over a new spool, with its pushes through a second handle. The spool passes the port's suite and
/// the further cases; the cases of the open points print the side the spool takes.
#[test]
fn the_cases_over_the_spool() {
    panic::set_hook(Box::new(|_| {}));
    let mut verdicts = Vec::new();
    for (name, case) in CASES {
        let mut spools = Spools::new("shipped-cases", false);
        spools.create();
        let verdict = caught(|| {
            let (reader, producer) = (spools.open(), spools.open());
            let push = |source: &SourceId, arrival: Arrival| {
                producer.push(source, arrival).expect("the append answers");
            };
            case(reader.intake(), &push, 1);
        });
        verdicts.push((name, verdict));
    }
    let _ = panic::take_hook();
    let mut panics = Vec::new();
    for (name, verdict) in &verdicts {
        match verdict {
            None => println!("{name}: passes"),
            Some(message) => {
                println!("{name}: panics ({message})");
                panics.push(*name);
            }
        }
    }
    assert_eq!(
        panics,
        [
            "a_source_with_no_push_reads_empty_at_the_start",
            "an_ack_past_the_last_delivery_is_kept_as_given"
        ],
        "the spool passes the suite and the further cases and takes its own side on two open points"
    );
}

/// The spool refuses a payload a byte past a stored body and a subject past an event's room.
#[test]
fn the_spool_refuses_a_push_past_the_bounds() {
    let mut spools = Spools::new("shipped-door", false);
    spools.create();
    let spool = spools.open();
    let source = SourceId::new("door").expect("a valid source");
    for arrival in [
        further::sized(MAX_PAYLOAD + 1, 0),
        further::sized(1, MAX_SUBJECTS + 1),
    ] {
        assert_eq!(
            spool.push(&source, arrival).map_err(|error| error.kind()),
            Err(PortErrorKind::Refused),
            "a push past a bound is refused"
        );
    }
}

/// A differing call in short: the call's first two words and each adapter's answer up to its first bracket.
fn class(difference: &intake_log::compare::Difference) -> String {
    let call: Vec<&str> = difference.what.split(' ').take(2).collect();
    let short = |answer: &str| answer.split(" [").next().unwrap_or_default().to_owned();
    format!(
        "{}: in-memory {}; spool {}",
        call.join(" "),
        short(&difference.in_memory),
        short(&difference.adapter)
    )
}

/// The spool and the in-memory adapter under the same sequences of seed 1: with every position inside the
/// caller's duty, then the same with the spool's base taken as the start position, then with positions outside
/// the duty as well. `INTAKE_LOG_SEQUENCES` sets the count of sequences, 300 without it.
#[test]
fn the_spool_under_the_seeded_comparison() {
    let sequences = std::env::var("INTAKE_LOG_SEQUENCES")
        .ok()
        .and_then(|count| count.parse().ok())
        .unwrap_or(300);
    let mut counts = Vec::new();
    for (lenient, duty) in [
        (false, Duty::Inside),
        (true, Duty::Inside),
        (true, Duty::Any),
    ] {
        let mut spools = Spools::new("shipped-compare", lenient);
        let (totals, differences) = run_over(&mut spools, 1, sequences, duty, false);
        println!("base taken as the start: {lenient}; {duty:?}; {totals:?}");
        let mut classes = BTreeMap::new();
        for difference in &differences {
            *classes.entry(class(difference)).or_insert(0_u64) += 1;
        }
        for (class, count) in &classes {
            println!("  {count} sequences first differ at a {class}");
        }
        if let Some(first) = differences.first() {
            println!("  the first: {first:?}");
        }
        println!(
            "  {} of {sequences} sequences hold a differing answer",
            differences.len()
        );
        counts.push((differences.len() as u64, classes.len()));
    }
    assert_eq!(
        counts[0].0, sequences,
        "every sequence differs where a source with no push is first read or its acknowledged position is"
    );
    assert_eq!(
        counts[1],
        (0, 0),
        "no answer differs inside the caller's duty with the base taken as the start"
    );
    assert!(
        counts[2].0 > 0,
        "an acknowledgement past the last delivery differs"
    );
}

/// The two points on which the spool's answers differ from the in-memory adapter's, each by its own call.
#[test]
fn the_spool_on_two_open_points() {
    let mut spools = Spools::new("shipped-points", false);
    let base = spools.create();
    let spool = spools.open();
    let source = SourceId::new("untouched").expect("a valid source");
    let empty = spool
        .intake()
        .read(&source, Position::START, 4)
        .expect("read answers");
    assert!(empty.arrivals().is_empty());
    assert_eq!(
        (
            empty.position().get(),
            spool.acked(&source).map(Position::get)
        ),
        (base, Ok(base)),
        "a source with no push reads empty at the spool's base, its acknowledged position"
    );
    let arrival = Arrival::new(
        tod_core::records::DeliveryKey::new("key").expect("a valid key"),
        tod_core::records::EventKind::new("case").expect("a valid label"),
        Vec::new(),
        vec![1],
    );
    let last = spool.push(&source, arrival).expect("the append answers");
    assert_eq!(
        last.get(),
        base + 1,
        "the first append takes the base plus one"
    );
    let past = Position::new(last.get() + 1).expect("a position above the last");
    assert_eq!(
        spool
            .intake()
            .ack(&source, past)
            .map_err(|error| error.kind()),
        Err(PortErrorKind::Refused),
        "an ack past the last delivery is refused"
    );
    let still = spool
        .intake()
        .read(&source, Position::START, 4)
        .expect("read answers");
    assert_eq!(
        still.arrivals().len(),
        1,
        "the refused ack leaves the delivery"
    );
}
