//! The made call sequences and the comparison with the in-memory adapter.

use blob_dir::compare::{Tally, run};
use blob_dir::scratch::Scratch;
use blob_dir::sequence::{Call, sequence, universe};
use blob_dir::{DirBlobStore, Durability};

#[test]
fn a_seed_and_an_index_give_one_sequence() {
    for index in 0..50 {
        let (first, second) = (sequence(7, index), sequence(7, index));
        assert_eq!(first.compartments, second.compartments);
        assert_eq!(first.payloads, second.payloads);
        assert_eq!(first.calls, second.calls);
        assert_ne!(
            first.calls,
            sequence(8, index).calls,
            "another seed gives other calls"
        );
    }
}

#[test]
fn the_sequences_reach_each_kind_of_call_and_payload() {
    let sequences: Vec<_> = (0..300).map(|index| sequence(1, index)).collect();
    let calls = || sequences.iter().flat_map(|sequence| &sequence.calls);
    assert!(calls().any(|call| matches!(call, Call::Put { .. })));
    assert!(calls().any(|call| matches!(call, Call::Get { .. })));
    assert!(calls().any(|call| matches!(call, Call::GetUnknown { .. })));
    assert!(calls().any(|call| matches!(call, Call::GetWithin { .. })));
    assert!(calls().any(|call| matches!(call, Call::GetWithinUnknown { .. })));
    for count in [0, 1, 4, 5, 16, 17, 40] {
        let drawn = calls()
            .any(|call| matches!(call, Call::PutBatch { payloads, .. } if payloads.len() == count));
        assert!(drawn, "a batch of {count} payloads");
    }
    for bound in [0, 4_096, 65_535, 1 << 32, u64::MAX] {
        let drawn =
            calls().any(|call| matches!(call, Call::GetWithin { bound: at, .. } if *at == bound));
        assert!(drawn, "a bounded read within {bound}");
    }
    assert!(calls().any(|call| matches!(call, Call::Reopen)));
    let payloads = || sequences.iter().flat_map(|sequence| &sequence.payloads);
    for len in [0, 1, 4_095, 4_096, 4_097, 65_535, 65_536, 65_537] {
        assert!(
            payloads().any(|payload| payload.len() == len),
            "a payload of {len} bytes"
        );
    }
    assert!(payloads().any(|payload| payload.len() > 100_000));
    for compartment in universe() {
        let drawn = sequences
            .iter()
            .any(|sequence| sequence.compartments.contains(&compartment));
        assert!(drawn, "{compartment:?} is drawn");
    }
    assert!(
        sequences
            .iter()
            .any(|sequence| sequence.compartments.len() == 4)
    );
}

#[test]
fn the_adapter_answers_as_the_in_memory_adapter_over_300_sequences() {
    let mut tally = Tally::default();
    for index in 0..300 {
        let scratch = Scratch::new("compare");
        let open = || DirBlobStore::new(scratch.path().join("root"), Durability::NoSync);
        tally.add(run(index, &sequence(1, index), &open));
    }
    assert_eq!(tally.differing, Vec::<String>::new());
    assert_eq!(tally.sequences, 300);
    assert!(tally.puts > 2_500 && tally.gets > 2_000 && tally.reopens > 300);
    assert!(tally.batches > 800 && tally.withins > 1_500);
}
