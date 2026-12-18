use record_log::Durability;
use record_log::compare::{Tally, run};
use record_log::mutant::Mutant;
use record_log::scratch::Scratch;

const CALLS: usize = 120;

fn first_difference(mutant: Option<Mutant>, sequences: u64) -> Option<u64> {
    let scratch = Scratch::new("compare");
    let mut tally = Tally::default();
    (0..sequences).find(|number| {
        let sequence = (1, *number, CALLS);
        run(
            sequence,
            &scratch.log(),
            mutant,
            Durability::Unsynced,
            &mut tally,
        )
        .is_some()
    })
}

#[test]
fn the_adapter_answers_as_the_in_memory_adapter() {
    let scratch = Scratch::new("compare");
    let mut tally = Tally::default();
    for number in 0..300 {
        let sequence = (1, number, CALLS);
        let difference = run(
            sequence,
            &scratch.log(),
            None,
            Durability::Unsynced,
            &mut tally,
        );
        assert_eq!(difference, None, "the answers of sequence {number}");
    }
    assert!(
        tally.commits_landed > 3_000,
        "the sequences commit: {tally:?}"
    );
    assert!(
        tally.pages_with_rows > 1_000,
        "the indexed reads find rows: {tally:?}"
    );
}

/// The test expects each listed mutant to match the adapter on seed 1, sequence numbers 0 through 399. Their
/// differences show under two host clocks, two threads, a version above 32 bits, more than 1,000 matching rows,
/// a body at its bound, or a read that fails.
const SAME_ANSWERS: &[Mutant] = &[
    Mutant::NowIsHostClock,
    Mutant::MarkNotInFrame,
    Mutant::CommitJudgesOutsideTheLock,
    Mutant::ScanReadsTwoStates,
    Mutant::GetVersionLow32,
    Mutant::ScanCapsAt1000,
    Mutant::SummaryCapsAt1000,
    Mutant::BodyBoundOneLess,
    Mutant::LastVersionWraps,
    Mutant::GuardOnlyCommitWritesNoMark,
    Mutant::FailedReadIsOutcomeUnknown,
];

#[test]
fn the_sequences_tell_the_wrong_variants_apart() {
    for mutant in Mutant::ALL {
        let found = first_difference(Some(*mutant), 400);
        let expected = !SAME_ANSWERS.contains(mutant);
        assert_eq!(
            found.is_some(),
            expected,
            "{} differs within 400 sequences: {found:?}",
            mutant.name()
        );
    }
}
