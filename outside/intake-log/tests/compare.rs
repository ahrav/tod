use intake_log::compare::{Duty, run};
use intake_log::mutant::Mutant;

/// The adapter and the in-memory adapter give the same answers over 300 sequences of each of two seeds.
#[test]
fn the_adapter_answers_as_the_in_memory_adapter() {
    for seed in [1, 2] {
        let (totals, differences) = run(seed, 300, None, (0, Duty::Any), false);
        assert_eq!(differences, [], "no answer differs under seed {seed}");
        assert_eq!(totals.sequences, 300);
        assert!(totals.pushes > 3_000 && totals.reads_answered > 3_000 && totals.acks > 1_000);
        assert!(totals.reads_refused > 100 && totals.reads_failed > 10 && totals.reopens > 100);
    }
}

/// With positions from a base the answers are the same, each position the base higher.
#[test]
fn positions_from_a_base_answer_the_same() {
    let base = 1_800_000_000_123 << 20;
    let (_, differences) = run(3, 300, None, (base, Duty::Any), false);
    assert_eq!(differences, [], "no answer differs from a base");
}

/// The comparison sees a variant that the suite passes and one that it refuses.
#[test]
fn a_variant_gives_a_differing_answer() {
    for mutant in [Mutant::SkipsEveryEighth, Mutant::AckKeepsNothing] {
        let (_, differences) = run(1, 300, Some(mutant), (0, Duty::Any), true);
        assert_eq!(
            differences.len(),
            1,
            "{mutant:?} differs within 300 sequences"
        );
    }
}
