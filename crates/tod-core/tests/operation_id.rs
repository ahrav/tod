//! Every split of one prefix of a text into a kind and a destination has the same concatenated bytes, so
//! the operation id must mark where the kind ends. The sample is the 6,112 splits of the prefixes of 2 to 128
//! bytes with kinds of up to 64 bytes, and the cases claim that `OperationId::derive` gives them distinct ids.

// `mod records` puts the cases under the filter `records::`, which also selects the cases of
// `tests/records.rs`.
mod records {
    mod operation_id {
        use std::collections::HashMap;
        use tod_core::records::{
            CompartmentId, DestinationId, EffectKind, OperationId, ScopeId, Serves, TaskId,
            Timestamp,
        };

        fn derive(kind: &str, destination: &str) -> OperationId {
            let scope = ScopeId::mint(Timestamp::from_millis(9), 1).unwrap();
            let task = TaskId::mint(Timestamp::from_millis(5), 7).unwrap();
            OperationId::derive(
                CompartmentId::of(scope),
                task,
                Serves::Goal,
                &EffectKind::new(kind).unwrap(),
                &DestinationId::new(destination).unwrap(),
            )
        }

        #[test]
        fn every_split_of_the_text_gets_its_own_id() {
            let text = &"abcdefghijklmnopqrstuvwxyz0123456789_-.".repeat(4)[..128];
            let mut kept: HashMap<OperationId, (usize, usize)> = HashMap::new();
            for n in 2..=128 {
                for k in 1..=64.min(n - 1) {
                    let id = derive(&text[..k], &text[k..n]);
                    if let Some(first) = kept.insert(id, (n, k)) {
                        panic!("(n, k) = {first:?} and {:?} share one id", (n, k));
                    }
                }
            }
            assert_eq!(kept.len(), 6_112);
        }

        /// The two actions have identical concatenated kind and destination bytes, so `OperationId::derive`
        /// must distinguish the 8-byte and 9-byte kinds.
        #[test]
        fn the_named_pair_gets_two_ids() {
            assert_ne!(
                derive("abcdefgh", "ijklmnopq"),
                derive("abcdefghi", "jklmnopq")
            );
        }
    }
}
