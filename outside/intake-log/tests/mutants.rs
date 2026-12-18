use std::panic::{self, AssertUnwindSafe};
use std::sync::Mutex;
use std::thread;

use intake_log::further;
use intake_log::mutant::{Mutant, Rule};
use intake_log::open;
use intake_log::reopening::Reopening;
use intake_log::scratch::Scratch;
use intake_log::turns::Turns;
use intake_log::{Durability, IntakeLog, MAX_PAYLOAD, MAX_SUBJECTS};
use tod_core::ports::intake::{Arrival, Intake, conformance};
use tod_core::records::{DeliveryKey, EventKind, SourceId, SubjectId, Timestamp};

const UNSYNCED: Durability = Durability::Unsynced;

fn caught(cases: impl FnOnce()) -> Option<String> {
    let payload = panic::catch_unwind(AssertUnwindSafe(cases)).err()?;
    let message = payload
        .downcast_ref::<String>()
        .map(String::as_str)
        .or_else(|| payload.downcast_ref::<&str>().copied())
        .unwrap_or("a panic with no message");
    let first = message.lines().next().unwrap_or_default();
    let first = first.trim_start_matches("assertion `left == right` failed: ");
    Some(first.chars().take(110).collect())
}

fn new_log(scratch: &Scratch) {
    drop(IntakeLog::create(&scratch.log(), 0, UNSYNCED).expect("a new log"));
}

fn push_through(log: &IntakeLog) -> impl Fn(&SourceId, Arrival) + '_ {
    |source, arrival| {
        log.push(source, arrival).expect("push answers");
    }
}

/// The suite over one handle that pushes, reads and acknowledges, under the runs of the core's case.
fn one_handle(mutant: Mutant) -> Option<String> {
    let scratch = Scratch::new("m-one");
    new_log(&scratch);
    caught(|| {
        let log = IntakeLog::open_broken(&scratch.log(), UNSYNCED, mutant).expect("the log");
        conformance(&log, &push_through(&log), 1);
        conformance(&log, &push_through(&log), 2);
    })
}

/// The suite over a reader's handle, with the pushes through a producer's handle of the same file.
fn two_handles(mutant: Mutant) -> Option<String> {
    let scratch = Scratch::new("m-two");
    new_log(&scratch);
    caught(|| {
        let producer = IntakeLog::open_broken(&scratch.log(), UNSYNCED, mutant).expect("the log");
        let reader = producer.handle().expect("a further handle");
        conformance(&reader, &push_through(&producer), 1);
        conformance(&reader, &push_through(&producer), 2);
    })
}

/// The suite over an intake that opens the file anew for each read, acknowledgement and push.
fn reopening(mutant: Mutant) -> Option<String> {
    let scratch = Scratch::new("m-reopen");
    new_log(&scratch);
    caught(|| {
        let intake = Reopening::broken(&scratch.log(), UNSYNCED, mutant);
        let push = |source: &SourceId, arrival: Arrival| {
            intake.push(source, arrival).expect("push answers");
        };
        conformance(&intake, &push, 1);
        conformance(&intake, &push, 2);
    })
}

/// The suite over two readers' handles that take the calls in turn, with the pushes through a producer's handle.
fn turns(mutant: Mutant) -> Option<String> {
    let scratch = Scratch::new("m-turns");
    new_log(&scratch);
    caught(|| {
        let producer = IntakeLog::open_broken(&scratch.log(), UNSYNCED, mutant).expect("the log");
        let handle = || producer.handle().expect("a further handle");
        let readers = Turns::new(vec![handle(), handle()]);
        conformance(&readers, &push_through(&producer), 1);
        conformance(&readers, &push_through(&producer), 2);
    })
}

type Case = fn(&dyn Intake, &dyn Fn(&SourceId, Arrival), u64);

const CASES: [(&str, Case); 9] = [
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
];

fn sized(payload: usize, subjects: usize) -> Arrival {
    let subject = SubjectId::mint(Timestamp::from_millis(0), 7).expect("time 0");
    Arrival::new(
        DeliveryKey::new("door").expect("a valid key"),
        EventKind::new("door").expect("a valid label"),
        vec![subject; subjects],
        vec![0x5a; payload],
    )
}

/// The first of the further cases that panics over one handle of the variant, with its message: the six in
/// the suite's form, the case that takes a control to fail a read, and the case of the adapter's own push.
fn further_over(mutant: Mutant) -> Option<(&'static str, String)> {
    for (name, case) in CASES {
        let scratch = Scratch::new("m-further");
        new_log(&scratch);
        let verdict = caught(|| {
            let log = IntakeLog::open_broken(&scratch.log(), UNSYNCED, mutant).expect("the log");
            case(&log, &push_through(&log), 1);
        });
        if let Some(message) = verdict {
            return Some((name, message));
        }
    }
    let scratch = Scratch::new("m-further");
    new_log(&scratch);
    let log = IntakeLog::open_broken(&scratch.log(), UNSYNCED, mutant).expect("the log");
    let fail = |source: &SourceId| log.fail_next_reads(source, 1);
    let failed = caught(|| {
        further::a_failed_read_changes_nothing(&log, &push_through(&log), &fail, 1);
    });
    if let Some(message) = failed {
        return Some(("a_failed_read_changes_nothing", message));
    }
    let source = SourceId::new("door").expect("a valid source");
    let door = [sized(MAX_PAYLOAD + 1, 0), sized(1, MAX_SUBJECTS + 1)]
        .into_iter()
        .all(|arrival| log.push(&source, arrival).is_err());
    (!door).then(|| {
        let message = "a push past a bound is refused".to_owned();
        ("a_push_past_the_bounds_is_refused", message)
    })
}

fn text(verdict: Option<&String>) -> String {
    match verdict {
        None => "GREEN".to_owned(),
        Some(message) => format!("red ({message})"),
    }
}

/// A variant with the suite's verdict in the four arrangements and, where all four are green, the first
/// further case that panics over it.
struct Row {
    mutant: Mutant,
    suite: [Option<String>; 4],
    further: Option<(&'static str, String)>,
}

const ARRANGEMENTS: [&str; 4] = ["one handle", "two handles", "two in turn", "reopening"];

impl Row {
    fn of(mutant: Mutant) -> Self {
        let suite = [
            one_handle(mutant),
            two_handles(mutant),
            turns(mutant),
            reopening(mutant),
        ];
        let further = match suite.iter().all(Option::is_none) {
            true => further_over(mutant),
            false => None,
        };
        Self {
            mutant,
            suite,
            further,
        }
    }

    fn green(&self) -> bool {
        self.suite.iter().all(Option::is_none)
    }
}

fn rows() -> Vec<Row> {
    let next = Mutex::new(Mutant::ALL.iter().copied());
    let done = Mutex::new(Vec::new());
    thread::scope(|scope| {
        for _ in 0..4 {
            scope.spawn(|| {
                loop {
                    let Some(mutant) = next.lock().expect("the list").next() else {
                        return;
                    };
                    let row = Row::of(mutant);
                    done.lock().expect("the verdicts").push(row);
                }
            });
        }
    });
    let mut done = done.into_inner().expect("the verdicts");
    done.sort_by_key(|row| row.mutant);
    done
}

/// The variants of a stated rule under which the suite returns in all four arrangements.
const GREEN: &[Mutant] = &[
    Mutant::SwapsInLongBatch,
    Mutant::MaxAboveSixIsUnbounded,
    Mutant::SkipsEveryEighth,
    Mutant::MaxKeptIn32Bits,
    Mutant::RestartsWhenDrained,
    Mutant::AckAtStartResets,
    Mutant::SourceCutAt16,
    Mutant::SourceFoldsCase,
    Mutant::RefusedAsUnavailable,
    Mutant::RefusedReadAcks,
    Mutant::PayloadLengthInOneByte,
    Mutant::EmptyPayloadReadsAsZero,
    Mutant::SubjectsAsSet,
    Mutant::KeepsTwoSubjects,
    Mutant::KindOfFirst,
    Mutant::CorrelationNeedsTask,
    Mutant::TaskNeedsCorrelation,
    Mutant::LongKeyCut,
    Mutant::FailedReadAcks,
    Mutant::FailedReadDropsFirst,
    Mutant::DoorTakesAnyPayload,
    Mutant::DoorTakesAnySubjects,
];

/// The variants of a stated rule under which the suite returns over one handle and panics in another
/// arrangement.
const GREEN_OVER_ONE_HANDLE: &[Mutant] = &[
    Mutant::RenumbersAtOpen,
    Mutant::OthersAcksUnseen,
    Mutant::KeepsInMemoryOnly,
    Mutant::AcksInMemoryOnly,
    Mutant::NoCatchUp,
];

/// The variants of a point the documents leave open under which the suite panics.
const RED_UNSTATED: &[Mutant] = &[];

/// The variants green in all four arrangements that no further case turns red.
const GREEN_BEHIND_FURTHER: &[Mutant] = &[];

#[test]
fn the_suite_over_each_variant() {
    panic::set_hook(Box::new(|_| {}));
    let rows = rows();
    let _ = panic::take_hook();
    let (mut green, mut one, mut red_unstated, mut red_legal, mut behind) =
        (vec![], vec![], vec![], vec![], vec![]);
    for rule in Rule::ALL {
        let of_rule: Vec<&Row> = rows
            .iter()
            .filter(|row| row.mutant.rule() == rule)
            .collect();
        println!(
            "\n{rule:?}: {} of {} green in all four. \"{}\"",
            of_rule.iter().filter(|row| row.green()).count(),
            of_rule.len(),
            rule.text()
        );
        for row in of_rule {
            println!("  {}: {}", row.mutant.name(), row.mutant.text());
            for (arrangement, verdict) in ARRANGEMENTS.iter().zip(&row.suite) {
                println!("    {arrangement:<12} {}", text(verdict.as_ref()));
            }
            match (&row.further, row.green()) {
                (Some((case, message)), _) => {
                    println!("    further      red in {case} ({message})")
                }
                (None, true) => println!("    further      GREEN"),
                (None, false) => {}
            }
            let stated = !matches!(rule, Rule::Legal | Rule::Unstated);
            match rule {
                Rule::Legal if !row.green() || row.further.is_some() => red_legal.push(row.mutant),
                Rule::Unstated if !row.green() => red_unstated.push(row.mutant),
                _ if stated && row.green() => green.push(row.mutant),
                _ if stated && row.suite[0].is_none() => one.push(row.mutant),
                _ => {}
            }
            if rule != Rule::Legal && row.green() && row.further.is_none() {
                behind.push(row.mutant);
            }
        }
    }
    let stated = |row: &&Row| !matches!(row.mutant.rule(), Rule::Legal | Rule::Unstated);
    println!(
        "\n{} variants; {} of a stated rule, {} of them green in all four and {} green over one handle alone; {} green behind the further cases",
        rows.len(),
        rows.iter().filter(stated).count(),
        green.len(),
        one.len(),
        behind.len()
    );
    assert_eq!(
        red_legal,
        [],
        "the suite and the further cases pass each variant the documents allow"
    );
    assert_eq!(
        green, GREEN,
        "the variants the suite passes in every arrangement"
    );
    assert_eq!(
        one, GREEN_OVER_ONE_HANDLE,
        "the variants the suite passes over one handle alone"
    );
    assert_eq!(
        red_unstated, RED_UNSTATED,
        "the open points the suite judges"
    );
    assert_eq!(
        behind, GREEN_BEHIND_FURTHER,
        "the variants no further case turns red"
    );
}
