//! Every split of one prefix of a text into a kind and a destination has the same concatenated bytes, so
//! the operation id must mark where the kind ends. The sample is the 6,112 splits of the prefixes of 2 to 128
//! bytes with kinds of up to 64 bytes, and the cases claim that `OperationId::derive` gives them distinct ids.
//! A third case claims distinct ids for a destination and the same destination behind its own 8 length bytes.

// `mod records` puts the cases under the filter `records::`, which also selects the cases of
// `tests/records.rs`.
mod records {
    mod operation_id {
        use std::collections::HashMap;
        use tod_core::records::{
            CompartmentId, DestinationId, EffectKind, OperationId, ScopeId, Serves, TaskId,
            Timestamp,
        };

        /// Label bytes, which every kind and destination of the cases is cut from.
        const LABEL_BYTES: &str = "abcdefghijklmnopqrstuvwxyz0123456789_-.";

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
            let text = &LABEL_BYTES.repeat(4)[..128];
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

        /// Under one kind, a destination of `L` bytes and the destination of `L`'s 8 little-endian bytes followed
        /// by the same `L` bytes get two ids, for `L` from 1 to 127. An encoding that drops the destination's
        /// length prefix at one length `M` from 9 to 135 alone gives the pair at `L = M - 8` one id.
        /// `DestinationId` holds a `str`, so `L` stops at 127: from 128 to 135 the first length byte is a lone
        /// byte of 0x80 or above, which no `str` holds. The kind has no such pair: the length bytes hold 0x00,
        /// which `EffectKind::new` refuses as a label byte.
        #[test]
        fn a_destination_and_its_framed_copy_get_two_ids() {
            let text = &LABEL_BYTES.repeat(4)[..127];
            for len in 1..=127 {
                let plain = &text[..len];
                let length = u64::try_from(len).unwrap().to_le_bytes();
                let framed = String::from_utf8([&length, plain.as_bytes()].concat()).unwrap();
                assert_ne!(
                    derive("send", plain),
                    derive("send", &framed),
                    "destination, L = {len}: the values of {len} and {} bytes share one id",
                    framed.len()
                );
            }
        }
    }
}
