#[path = "support/eval_world.rs"]
#[allow(
    dead_code,
    reason = "each test binary that mounts the world uses a part of it"
)]
mod eval_world;

mod examples {
    use tod_sim::eval::case::{Case, CaseId, Label, Split, Verdict};

    pub const H0: &str = "af1349b9f5f9a1a6a0404dea36dcc9499bcb25c9adc112b7cc9a93cae41f3262";
    pub const H1: &str = "16f40bb4a20aad5ff7f803a69c7a53eb97e5f6b3dea89562db2e7d49d189f61c";
    pub const H2: &str = "aea17f7eb5ecf5d920b56499902fcec6b5ef2e92c00a93cd3f1a1e38d87a5383";
    pub const H3: &str = "830769eee6342a032a27ee66d06dfed7df956b07874e764340fc3f9bb5f4c73e";
    pub const H4: &str = "fe7eb1ce8549a9cb781ad47b6940c68ec93ac3a52180995cac709a3fda76b90c";
    pub const P1: &[u8] = b"build 41 of atlas failed: test login_times_out";
    pub const P2: &[u8] = &[0xff, 0x00, 0x62, 0x75, 0x69, 0x6c, 0x64];
    pub const P3: &[u8] = b"nightly run of cedar: test export_csv fails";
    pub const P4: &[u8] = &[
        0x63, 0x61, 0x66, 0xc3, 0xa9, 0x20, 0x62, 0x75, 0x69, 0x6c, 0x64, 0x20, 0xf0, 0x9f, 0x98,
        0x80,
    ];

    pub const A_WRITTEN: &str = r#"{"did":{"verdict":"new"},"id":"atlas-0001","inputs":[{"address":"16f40bb4a20aad5ff7f803a69c7a53eb97e5f6b3dea89562db2e7d49d189f61c","text":"build 41 of atlas failed: test login_times_out"},{"address":"aea17f7eb5ecf5d920b56499902fcec6b5ef2e92c00a93cd3f1a1e38d87a5383","hex":"ff006275696c64"}],"label":"distinct","project":"atlas","split":"dev","v":1}"#;
    pub const B_WRITTEN: &str = r#"{"did":{"verdict":"repeat"},"id":"cedar-0007","inputs":[{"address":"830769eee6342a032a27ee66d06dfed7df956b07874e764340fc3f9bb5f4c73e","text":"nightly run of cedar: test export_csv fails"},{"address":"fe7eb1ce8549a9cb781ad47b6940c68ec93ac3a52180995cac709a3fda76b90c"}],"label":"duplicate","project":"cedar","split":"holdout","v":1}"#;
    pub const A_REWRITTEN: &str = r#"{"did": {"verdict": "new"}, "id": "atlas-0001", "inputs": [{"address": "16f40bb4a20aad5ff7f803a69c7a53eb97e5f6b3dea89562db2e7d49d189f61c", "text": "build 41 of atlas failed: test login_times_out"}, {"address": "aea17f7eb5ecf5d920b56499902fcec6b5ef2e92c00a93cd3f1a1e38d87a5383", "hex": "ff006275696c64"}], "label": "distinct", "project": "atlas", "split": "dev", "v": 1}"#;
    pub const B_REWRITTEN: &str = r#"{"did": {"verdict": "repeat"}, "id": "cedar-0007", "inputs": [{"address": "830769eee6342a032a27ee66d06dfed7df956b07874e764340fc3f9bb5f4c73e", "text": "nightly run of cedar: test export_csv fails"}, {"address": "fe7eb1ce8549a9cb781ad47b6940c68ec93ac3a52180995cac709a3fda76b90c"}], "label": "duplicate", "project": "cedar", "split": "holdout", "v": 1}"#;
    pub const A_BY_HAND: &str = r#"{
  "v": 1,
  "id": "atlas-0001",
  "split": "dev",
  "label": "distinct",
  "project": "atlas",
  "inputs": [
    {
      "address": "16f40bb4a20aad5ff7f803a69c7a53eb97e5f6b3dea89562db2e7d49d189f61c",
      "text": "build 41 of atlas failed: test login_times_out"
    },
    {
      "hex": "ff006275696c64",
      "address": "aea17f7eb5ecf5d920b56499902fcec6b5ef2e92c00a93cd3f1a1e38d87a5383"
    }
  ],
  "did": {
    "verdict": "new"
  }
}
"#;
    pub const B_BY_HAND: &str = r#"{
  "id": "cedar-0007",
  "v": 1,
  "split": "holdout",
  "label": "duplicate",
  "project": "cedar",
  "inputs": [
    {"address": "830769eee6342a032a27ee66d06dfed7df956b07874e764340fc3f9bb5f4c73e", "text": "nightly run of cedar: test export_csv fails"},
    {"address": "fe7eb1ce8549a9cb781ad47b6940c68ec93ac3a52180995cac709a3fda76b90c"}
  ],
  "did": {"verdict": "repeat"}
}"#;

    pub fn case(
        id: &str,
        (split, label, project): (Split, Label, &str),
        inputs: &[(&str, Option<&[u8]>)],
        verdict: Option<Verdict>,
    ) -> Case {
        let id = CaseId::new(id).expect("a valid id");
        let inputs = inputs
            .iter()
            .map(|(address, bytes)| ((*address).to_owned(), bytes.map(<[u8]>::to_vec)));
        let built = Case::new(id, split, label, project, inputs.collect(), verdict);
        built.expect("a case of the examples")
    }

    pub fn example_a() -> Case {
        let about = (Split::Dev, Label::Distinct, "atlas");
        case(
            "atlas-0001",
            about,
            &[(H1, Some(P1)), (H2, Some(P2))],
            Some(Verdict::New),
        )
    }

    pub fn example_b() -> Case {
        let about = (Split::Holdout, Label::Duplicate, "cedar");
        case(
            "cedar-0007",
            about,
            &[(H3, Some(P3)), (H4, None)],
            Some(Verdict::Repeat),
        )
    }

    pub fn example_c() -> Case {
        case(
            "atlas-0002",
            (Split::Dev, Label::Quiet, "atlas"),
            &[(H0, Some(&[]))],
            None,
        )
    }
}

mod acceptance {
    mod p9 {
        mod case_file {
            use tod_sim::eval::case::{Pin, pin, read};

            use crate::examples::{
                A_BY_HAND, A_REWRITTEN, A_WRITTEN, B_BY_HAND, B_REWRITTEN, B_WRITTEN, H0, H4, P1,
                P2, P4, example_a, example_b,
            };

            #[track_caller]
            fn pinned(answer: Pin) -> Vec<Vec<u8>> {
                match answer {
                    Pin::Replayable(pinned) => pinned.inputs().to_vec(),
                    other => panic!("{other:?} where the case is replayable"),
                }
            }

            #[test]
            fn a_and_b_read_to_equal_cases_in_three_spellings_with_literal_pins() {
                for text in [A_BY_HAND, A_WRITTEN, A_REWRITTEN] {
                    let case = read(text).expect("a spelling of A");
                    assert_eq!(case, example_a(), "{text}");
                    assert_eq!(pinned(pin(&case)), [P1, P2], "{text}");
                }
                for text in [B_BY_HAND, B_WRITTEN, B_REWRITTEN] {
                    let case = read(text).expect("a spelling of B");
                    assert_eq!(case, example_b(), "{text}");
                    assert_eq!(pin(&case), Pin::Unreplayable(vec![H4.to_owned()]), "{text}");
                }
            }

            #[test]
            fn a_text_spelled_with_escapes_pins_its_decoded_bytes() {
                let text = format!(
                    r#"{{"did": {{}}, "id": "cedar-0008", "inputs": [{{"address": "{H4}", "text": "caf\u00e9 build \ud83d\ude00"}}, {{"address": "{H0}", "hex": ""}}], "label": "quiet", "project": "cedar", "split": "dev", "v": 1}}"#
                );
                let case = read(&text).expect("the escaped text under H4");
                assert_eq!(pinned(pin(&case)), [P4, &[]]);
            }
        }

        mod pin_check {
            use tod_sim::eval::case::{Label, Pin, Split, Verdict, pin};

            use crate::examples::{
                H0, H1, H2, H3, H4, P1, P2, case, example_a, example_b, example_c,
            };

            const A_ABOUT: (Split, Label, &str) = (Split::Dev, Label::Distinct, "atlas");
            const B_ABOUT: (Split, Label, &str) = (Split::Holdout, Label::Duplicate, "cedar");

            #[derive(Debug, PartialEq, Eq)]
            enum Answer {
                Replayable(Vec<Vec<u8>>),
                Refused(&'static str),
                Unreplayable(Vec<&'static str>),
            }

            fn answer(pin: Pin) -> Answer {
                match pin {
                    Pin::Replayable(pinned) => Answer::Replayable(pinned.inputs().to_vec()),
                    Pin::Refused(address) => Answer::Refused(literal(&address)),
                    Pin::Unreplayable(expired) => Answer::Unreplayable(
                        expired.iter().map(|address| literal(address)).collect(),
                    ),
                }
            }

            fn literal(address: &str) -> &'static str {
                let known = [H0, H1, H2, H3, H4]
                    .into_iter()
                    .find(|known| *known == address);
                known.unwrap_or_else(|| panic!("{address:?} is none of the five addresses"))
            }

            #[test]
            fn the_pin_check_answers_each_of_seven_rows_by_precedence() {
                let p1_changed: &[u8] = b"build 42 of atlas failed: test login_times_out";
                let p2_changed: &[u8] = &[0xff, 0x00, 0x62, 0x75, 0x69, 0x6c, 0x65];
                let p3_changed: &[u8] = b"nightly run of cedar: test export_csv failed";
                let (new, repeat) = (Some(Verdict::New), Some(Verdict::Repeat));
                let rows = [
                    (
                        example_a(),
                        Answer::Replayable(vec![P1.to_vec(), P2.to_vec()]),
                    ),
                    (
                        case(
                            "atlas-0001",
                            A_ABOUT,
                            &[(H1, Some(p1_changed)), (H2, Some(P2))],
                            new,
                        ),
                        Answer::Refused(H1),
                    ),
                    (
                        case(
                            "atlas-0001",
                            A_ABOUT,
                            &[(H1, Some(P1)), (H2, Some(p2_changed))],
                            new,
                        ),
                        Answer::Refused(H2),
                    ),
                    (example_b(), Answer::Unreplayable(vec![H4])),
                    (
                        case(
                            "cedar-0007",
                            B_ABOUT,
                            &[(H3, Some(p3_changed)), (H4, None)],
                            repeat,
                        ),
                        Answer::Refused(H3),
                    ),
                    (
                        case(
                            "cedar-0007",
                            B_ABOUT,
                            &[(H4, None), (H1, Some(p1_changed))],
                            repeat,
                        ),
                        Answer::Refused(H1),
                    ),
                    (example_c(), Answer::Replayable(vec![Vec::new()])),
                ];
                for (row, (case, expected)) in rows.into_iter().enumerate() {
                    assert_eq!(answer(pin(&case)), expected, "row {row}");
                }
            }
        }

        mod recorder {
            use tod_core::ports::record_store::{RecordKind, RecordStore};
            use tod_core::records::{
                ContentHash, EventId, EventStatus, TaskId, TaskState, Timestamp,
            };
            use tod_sim::eval::case::{Case, CaseId, Label, Pin, Split, pin, read, render};
            use tod_sim::eval::recorder::{RecordError, record};
            use tod_sim::seed::read_seed;

            use crate::eval_world::{Blobs, Fault, World};
            use crate::examples::{H1, H3, P1, P2, P3, P4};

            fn seed() -> u64 {
                read_seed().expect("TOD_SEED reads as a seed")
            }

            fn recorded(world: &World, blobs: &Blobs, task: TaskId) -> Result<Case, RecordError> {
                let id = CaseId::new("atlas-0003").expect("a valid id");
                let store = world.ports.record_store();
                record(store, blobs, task, id, Split::Dev, Label::Distinct, "atlas")
            }

            #[track_caller]
            fn pinned(case: &Case) -> Vec<Vec<u8>> {
                match pin(case) {
                    Pin::Replayable(pinned) => pinned.inputs().to_vec(),
                    other => panic!("{other:?} where the recorded case is replayable"),
                }
            }

            #[track_caller]
            fn one(events: &[EventId]) -> EventId {
                let [event] = events[..] else {
                    panic!("{} events where one stands", events.len());
                };
                event
            }

            fn two_handled(world: &World, first: &[u8], second: &[u8]) -> (TaskId, [EventId; 2]) {
                let goal = one(&world.intake(vec![World::arrival("goal-1", first)]));
                let task = world.bind(goal);
                world.ports.record_store().advance(1_000);
                let next =
                    one(&world.intake(vec![World::arrival("step-1", second).with_task(task)]));
                world.finish(task, vec![goal, next]);
                (task, [goal, next])
            }

            #[test]
            fn the_case_holds_exactly_the_handled_events_of_its_task() {
                let world = World::new(seed());
                let goal = one(&world.intake(vec![World::arrival("goal-1", P1)]));
                let task = world.bind(goal);
                world.ports.record_store().advance(1_000);
                let next = one(&world.intake(vec![World::arrival("step-1", P3).with_task(task)]));
                let other_goal = one(&world.intake(vec![World::arrival("goal-2", P2)]));
                let other = world.bind(other_goal);
                world.finish(other, vec![other_goal]);
                world.finish(task, vec![goal, next]);
                let late = one(&world.intake(vec![World::arrival("late-1", P4).with_task(task)]));
                let late = world.event(late);
                assert_eq!(late.task, Some(task), "the late arrival names the task");
                assert_eq!(
                    late.status,
                    EventStatus::Pending,
                    "the late arrival stays pending"
                );
                assert_eq!(world.event(other_goal).status, EventStatus::Handled);
                assert_eq!(world.event(other_goal).task, Some(other));
                let case = recorded(&world, &world.blobs(Fault::None), task).expect("a case");
                assert_eq!(pinned(&case), [P1, P3]);
            }

            #[test]
            fn the_recorder_refuses_each_task_by_its_reason() {
                let world = World::new(seed());
                let blobs = world.blobs(Fault::None);
                let pending = world.bind(one(&world.intake(vec![World::arrival("goal-1", P1)])));
                let refused = recorded(&world, &blobs, pending);
                assert_eq!(refused, Err(RecordError::NotDone(TaskState::Pending)));
                let absent =
                    TaskId::mint(Timestamp::from_millis(7), 7).expect("a time inside the id range");
                assert_eq!(recorded(&world, &blobs, absent), Err(RecordError::NoTask));
                let empty = world.bind(one(&world.intake(vec![World::arrival("goal-2", P3)])));
                world.finish(empty, Vec::new());
                assert_eq!(
                    recorded(&world, &blobs, empty),
                    Err(RecordError::NoHandledEvent)
                );
            }

            #[test]
            fn inputs_of_two_intake_calls_stand_in_arrival_order() {
                assert!(
                    ContentHash::of(P3) > ContentHash::of(P1),
                    "the addresses oppose the arrivals"
                );
                let world = World::new(seed());
                let (task, [first, second]) = two_handled(&world, P3, P1);
                assert!(world.event(first).created_at < world.event(second).created_at);
                let case = recorded(&world, &world.blobs(Fault::None), task).expect("a case");
                assert_eq!(pinned(&case), [P3, P1]);
            }

            fn one_call(seed: u64, pair: [&[u8]; 2]) -> Vec<Vec<u8>> {
                let world = World::new(seed);
                let goal = one(&world.intake(vec![World::arrival("goal-1", P2)]));
                let task = world.bind(goal);
                world.ports.record_store().advance(1_000);
                let first = World::arrival("step-1", pair[0]).with_task(task);
                let second = World::arrival("step-2", pair[1]).with_task(task);
                let events = world.intake(vec![first, second]);
                let [one_time, other_time] =
                    [events[0], events[1]].map(|event| world.event(event).created_at);
                assert_eq!(one_time, other_time, "one intake call stamps one time");
                assert!(world.event(goal).created_at < one_time);
                let mut handled = events;
                handled.insert(0, goal);
                world.finish(task, handled);
                pinned(&recorded(&world, &world.blobs(Fault::None), task).expect("a case"))
            }

            #[test]
            fn inputs_of_one_intake_call_stand_in_address_order_in_both_worlds() {
                assert!(
                    ContentHash::of(P1) < ContentHash::of(P3),
                    "the address order of the pair"
                );
                let seed = seed();
                for pair in [[P1, P3], [P3, P1]] {
                    assert_eq!(
                        one_call(seed, pair),
                        [P2, P1, P3],
                        "the pair arrives as {pair:?}"
                    );
                }
            }

            #[test]
            fn two_arrivals_of_equal_payload_give_two_equal_inputs() {
                assert_eq!(one_call(seed(), [P1, P1]), [P2, P1, P1]);
            }

            #[test]
            fn the_recorder_writes_nothing_and_its_case_reads_back() {
                let world = World::new(seed());
                let (task, _) = two_handled(&world, P1, P3);
                let handle = world.ports.record_store().worker();
                let scans = || RecordKind::ALL.map(|kind| handle.scan(kind).expect("a scan"));
                let (commits, before) = (handle.commits(), scans());
                let blobs = world.blobs(Fault::None);
                let id = CaseId::new("atlas-0003").expect("a valid id");
                let case = record(
                    &handle,
                    &blobs,
                    task,
                    id,
                    Split::Dev,
                    Label::Distinct,
                    "atlas",
                );
                let case = case.expect("a case");
                assert_eq!(
                    (handle.commits(), scans()),
                    (commits, before),
                    "the store is unchanged"
                );
                assert_eq!(blobs.puts(), 0, "the recorder puts no blob");
                assert_eq!(case.verdict(), None);
                assert!(
                    render(&case).starts_with(r#"{"did":{},"#),
                    "the recorded did is {{}}"
                );
                assert_eq!(case.addresses().collect::<Vec<_>>(), [H1, H3]);
                assert_eq!(pinned(&case), [P1, P3]);
                assert_eq!(read(&render(&case)), Ok(case));
            }

            #[test]
            fn a_missing_blob_expires_its_input_and_other_bytes_end_the_call() {
                let world = World::new(seed());
                let (task, _) = two_handled(&world, P1, P3);
                let missing = world.blobs(Fault::Missing(ContentHash::of(P3)));
                let case = recorded(&world, &missing, task).expect("a case");
                assert_eq!(pin(&case), Pin::Unreplayable(vec![H3.to_owned()]));
                let other = world.blobs(Fault::Other(ContentHash::of(P3)));
                assert_eq!(
                    recorded(&world, &other, task),
                    Err(RecordError::Changed(H3.to_owned()))
                );
            }
        }
    }
}
