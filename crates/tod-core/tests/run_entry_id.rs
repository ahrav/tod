//! `run_entry_id` is pinned by the ticket's known answers, so a change of its framing fails here before any
//! stored entry moves.

mod trace {
    mod run_entry_id {
        use tod_core::records::{RunId, Timestamp, TraceId};
        use tod_core::trace::{TraceLabel, run_entry_id};

        fn hex(bytes: &[u8]) -> String {
            bytes.iter().map(|byte| format!("{byte:02x}")).collect()
        }

        fn run(millis: u64, draw: u128) -> RunId {
            RunId::mint(Timestamp::from_millis(millis), draw).unwrap()
        }

        #[test]
        fn the_known_answers_hold() {
            let run = run(1_700_000_000_000, 0x0102_0304_0506_0708_090a);
            assert_eq!(hex(&run.to_bytes()), "018bcfe568000102030405060708090a");
            let answers = [
                (
                    TraceLabel::Checkpoint,
                    0,
                    "018bcfe5680046b46430034cdd5e5252",
                ),
                (TraceLabel::Input, 0, "018bcfe56800f5fcfeeda7cb7be987bd"),
                (TraceLabel::Request, 0, "018bcfe56800c779fe0833af83bbe860"),
                (TraceLabel::Output, 0, "018bcfe56800afa0ab7c393803ea33a2"),
                (TraceLabel::Fault, 0, "018bcfe568007d8eb92cc24b644f455d"),
                (TraceLabel::Input, 1, "018bcfe5680023faa6142f7ce5b522de"),
                (
                    TraceLabel::LateOutput,
                    0,
                    "018bcfe568004e096b56d44c5ffd5112",
                ),
            ];
            for (label, position, want) in answers {
                let id = run_entry_id(run, label, position);
                assert_eq!(hex(&id.to_bytes()), want, "{label:?} at {position}");
            }
        }

        #[test]
        fn each_input_changed_alone_changes_the_id() {
            let base_run = run(1_700_000_000_000, 0x0102_0304_0506_0708_090a);
            let other = run(1_700_000_000_000, 0x0102_0304_0506_0708_090b);
            let later = run(1_700_000_000_001, 0x0102_0304_0506_0708_090a);
            let base = run_entry_id(base_run, TraceLabel::Input, 7);
            let changed = [
                run_entry_id(other, TraceLabel::Input, 7),
                run_entry_id(later, TraceLabel::Input, 7),
                run_entry_id(base_run, TraceLabel::Output, 7),
                run_entry_id(base_run, TraceLabel::Input, 8),
                run_entry_id(base_run, TraceLabel::Input, 7 | (1 << 32)),
            ];
            for (at, id) in changed.iter().enumerate() {
                assert_ne!(*id, base, "change {at} moves the id");
            }
            for (from, id) in [(base_run, base), (other, changed[0]), (later, changed[1])] {
                let rule = "the id's time part is the run id's";
                assert_eq!(id.to_bytes()[..6], from.to_bytes()[..6], "{rule}");
            }
            let labels = [
                TraceLabel::Request,
                TraceLabel::Output,
                TraceLabel::LateOutput,
                TraceLabel::Checkpoint,
                TraceLabel::Input,
                TraceLabel::Fault,
            ];
            let mut ids: Vec<TraceId> = labels
                .iter()
                .flat_map(|&label| (0..4).map(move |at| run_entry_id(base_run, label, at)))
                .collect();
            ids.sort_unstable();
            ids.dedup();
            assert_eq!(
                ids.len(),
                labels.len() * 4,
                "each label and position has its own id"
            );
        }
    }
}
