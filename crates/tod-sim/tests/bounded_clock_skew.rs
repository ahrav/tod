use std::io;

use tod_core::verbs::LEASE_TERM_MS;
use tod_sim::engine::witness::{EPISODE_3, ROW_1_ACKED};
use tod_sim::faults::KIND_OFFSET;
use tod_sim::report::{Word, run_case};
use tod_sim::roles::intake::PROBE_FAILURE_STORED;
use tod_sim::roles::tasks::witness::{RECEIPT_AGAIN, SEND_DENIED};
use tod_sim::roles::waits::witness::{ROW_12_SLOT_CLOCK, WAIT_AGAIN};
use tod_sim::scenarios::{authority, burst, tasks, waits};

#[test]
fn the_six_invariant_cases_recover_with_clock_skew_inside_one_lease() {
    let cases = tod_sim::cases::all();
    for (name, seed, witness) in [
        (burst::I1, 4, ROW_1_ACKED),
        (tasks::I2, 23, RECEIPT_AGAIN),
        (waits::I3, 14, WAIT_AGAIN),
        (authority::I4, 63, SEND_DENIED),
        (burst::I5, 23, PROBE_FAILURE_STORED),
        (waits::I6_CRASH, 43, EPISODE_3),
        (waits::I6_CRASH, 78, ROW_12_SLOT_CLOCK),
    ] {
        let report = run_case(&cases, name, Ok(seed), &mut io::sink())
            .unwrap_or_else(|error| panic!("{error}"));
        let offsets = report
            .trace
            .records()
            .iter()
            .filter(|d| d.kind == KIND_OFFSET)
            .map(|d| d.value.cast_signed());
        let (low, high) = offsets.fold((0_i64, 0_i64), |(low, high), ms| {
            (low.min(ms), high.max(ms))
        });
        let span = high.abs_diff(low);
        assert!(
            report.words.contains(&Word::Skew) && (1..LEASE_TERM_MS).contains(&span),
            "{name} seed {seed}: clock offsets {low}..={high} ms including the store"
        );
        assert!(
            report.witnesses.get(witness).is_some_and(|&n| n > 0),
            "{name} seed {seed}: missing {witness}"
        );
    }
}
