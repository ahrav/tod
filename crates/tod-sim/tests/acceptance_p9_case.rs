#[path = "support/eval_world.rs"]
#[allow(
    dead_code,
    reason = "each test binary that mounts the world uses a part of it"
)]
mod eval_world;

mod examples {
    use tod_sim::eval::case::{Case, CaseId, Label, Pin, Split, Verdict};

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

    pub fn answer(pin: Pin) -> Result<Vec<Vec<u8>>, Pin> {
        match pin {
            Pin::Replayable(pinned) => Ok(pinned.inputs().to_vec()),
            other => Err(other),
        }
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
            use tod_sim::eval::case::{Pin, pin, read, render};

            use crate::examples::{
                A_BY_HAND, A_REWRITTEN, A_WRITTEN, B_BY_HAND, B_REWRITTEN, B_WRITTEN, H0, H2, H4,
                P1, P2, P4, answer, example_a, example_b,
            };

            #[test]
            fn a_and_b_read_to_equal_cases_in_three_spellings_with_literal_pins() {
                for text in [A_BY_HAND, A_WRITTEN, A_REWRITTEN] {
                    let case = read(text).expect("a spelling of A");
                    assert_eq!(render(&case), A_WRITTEN, "{text}");
                    assert_eq!(case, example_a(), "{text}");
                    assert_eq!(
                        answer(pin(&case)),
                        Ok(vec![P1.to_vec(), P2.to_vec()]),
                        "{text}"
                    );
                }
                for text in [B_BY_HAND, B_WRITTEN, B_REWRITTEN] {
                    let case = read(text).expect("a spelling of B");
                    assert_eq!(render(&case), B_WRITTEN, "{text}");
                    assert_eq!(case, example_b(), "{text}");
                    assert_eq!(pin(&case), Pin::Unreplayable(vec![H4.to_owned()]), "{text}");
                }
            }

            #[test]
            fn a_text_spelled_with_escapes_pins_its_decoded_bytes() {
                let text = format!(
                    r#"{{"did": {{}}, "id": "cedar-0008", "inputs": [{{"address": "{H4}", "text": "caf\u00e9 build \ud83d\ude00"}}, {{"address": "{H2}", "hex": "ff006275696c64"}}], "label": "quiet", "project": "cedar", "split": "dev", "v": 1}}"#
                );
                let case = read(&text).expect("the escaped text under H4");
                assert_eq!(answer(pin(&case)), Ok(vec![P4.to_vec(), P2.to_vec()]));
                let text = format!(
                    r#"{{"did": {{}}, "id": "cedar-0008", "inputs": [{{"address": "{H4}", "text": "caf\u00e9 build \ud83d\ude00"}}, {{"address": "{H0}", "hex": ""}}], "label": "quiet", "project": "cedar", "split": "dev", "v": 1}}"#
                );
                let case = read(&text).expect("the escaped text under H4");
                let pinned = answer(pin(&case)).expect("a replayable case");
                assert_eq!(pinned, [P4, &[]]);
            }
        }

        mod pin_check {
            use tod_sim::eval::case::{Pin, pin, read};

            use crate::examples::{
                A_WRITTEN, B_WRITTEN, H1, H2, H3, H4, P1, P2, answer, example_a, example_b,
                example_c,
            };

            #[test]
            fn the_pin_check_answers_each_of_seven_rows_by_precedence() {
                let edited = |written: &str, from: &str, to: &str| {
                    assert_eq!(
                        written.matches(from).count(),
                        1,
                        "the text holds {from:?} once"
                    );
                    read(&written.replacen(from, to, 1)).expect("a text with one byte changed")
                };
                let a = |from, to| edited(A_WRITTEN, from, to);
                let b = |from, to| edited(B_WRITTEN, from, to);
                let b_reordered = format!(
                    r#"{{"did":{{"verdict":"repeat"}},"id":"cedar-0007","inputs":[{{"address":"{H4}"}},{{"address":"{H1}","text":"build 42 of atlas failed: test login_times_out"}}],"label":"duplicate","project":"cedar","split":"holdout","v":1}}"#
                );
                let b_reordered =
                    read(&b_reordered).expect("an expired input ahead of a changed one");
                let refused = |address: &str| Err(Pin::Refused(address.to_owned()));
                let rows = [
                    (example_a(), Ok(vec![P1.to_vec(), P2.to_vec()])),
                    (a("build 41", "build 42"), refused(H1)),
                    (a("6c64\"", "6c65\""), refused(H2)),
                    (example_b(), Err(Pin::Unreplayable(vec![H4.to_owned()]))),
                    (b("csv fails", "csv failz"), refused(H3)),
                    (b_reordered, refused(H1)),
                    (example_c(), Ok(vec![Vec::new()])),
                ];
                for (row, (case, expected)) in rows.into_iter().enumerate() {
                    assert_eq!(answer(pin(&case)), expected, "row {row}");
                }
            }
        }

        mod recorder {
            use tod_core::port_error::PortErrorKind;
            use tod_core::ports::blob_store::BlobStore;
            use tod_core::ports::record_store::{
                Expect, Record, RecordKind, RecordStore, Transaction,
            };
            use tod_core::records::{
                CancelRule, ContentHash, CorrelationId, EventId, EventStatus, Key, TaskId,
                TaskState, Timestamp, Trigger, WaitState, WorkerId,
            };
            use tod_core::verbs::{SettleOutcome, Settlement, StepEnd, WaitRequest};
            use tod_sim::eval::case::{
                Case, CaseId, Label, Limits, Oversize, Pin, Refusal, Split, pin, read, render,
            };
            use tod_sim::eval::recorder::{RecordError, record};
            use tod_sim::seed::read_seed;

            use crate::eval_world::{Blobs, Reply, RowFault, Rows, World, broken};
            use crate::examples::{H1, H2, H3, H4, P1, P2, P3, P4, answer};

            const ROOM: Limits = Limits {
                text: usize::MAX,
                inputs: usize::MAX,
                bytes: usize::MAX,
            };

            struct About {
                id: &'static str,
                split: Split,
                label: Label,
                project: &'static str,
            }

            const ATLAS: About = About {
                id: "atlas-0003",
                split: Split::Dev,
                label: Label::Distinct,
                project: "atlas",
            };

            fn seed() -> u64 {
                read_seed().expect("TOD_SEED reads as a seed")
            }

            #[track_caller]
            fn recorded_with(
                world: &World,
                fault: RowFault,
                blobs: &Blobs,
                task: TaskId,
                (about, limits): (&About, &Limits),
            ) -> Result<Case, RecordError> {
                let handle = world.ports.record_store().worker();
                let scans = || RecordKind::ALL.map(|kind| handle.scan(kind).expect("a scan"));
                let (commits, before) = (handle.commits(), scans());
                let rows = Rows {
                    inner: &handle,
                    fault,
                };
                let id = CaseId::new(about.id).expect("a valid id");
                let (split, label) = (about.split, about.label);
                let case = record(&rows, blobs, task, id, split, label, about.project, limits);
                assert_eq!(
                    (handle.commits(), scans()),
                    (commits, before),
                    "the store is unchanged"
                );
                assert_eq!(blobs.puts(), 0, "the recorder puts no blob");
                case
            }

            #[track_caller]
            fn recorded(
                world: &World,
                replies: &[(ContentHash, Reply)],
                task: TaskId,
            ) -> Result<Case, RecordError> {
                let blobs = world.blobs(replies);
                recorded_with(world, RowFault::None, &blobs, task, (&ATLAS, &ROOM))
            }

            #[track_caller]
            fn pinned_of(case: Result<Case, RecordError>) -> Vec<Vec<u8>> {
                match answer(pin(&case.expect("a case"))) {
                    Ok(bytes) => bytes,
                    Err(other) => panic!("{other:?} where the recorded case is replayable"),
                }
            }

            #[track_caller]
            fn pinned(world: &World, task: TaskId) -> Vec<Vec<u8>> {
                pinned_of(recorded(world, &[], task))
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
                let correlation =
                    CorrelationId::mint(Timestamp::from_millis(5), 5).expect("a correlation id");
                let wait = WaitRequest::new(
                    correlation,
                    Trigger::CompletionEvent,
                    Timestamp::from_millis(9_000_000),
                    CancelRule::WithTask,
                );
                world.step(task, vec![goal], vec![wait], StepEnd::Continue);
                world.ports.record_store().advance(1_000);
                let arrival = World::arrival("step-1", P3).with_correlation_id(correlation);
                let next = one(&world.intake(vec![arrival]));
                let settle = |id| {
                    world
                        .kernel
                        .settle_wait(correlation, Settlement::Completion(id))
                };
                assert_eq!(settle(next), Ok(SettleOutcome::Settled));
                let other_goal = one(&world.intake(vec![World::arrival("goal-2", P2)]));
                let other = world.bind(other_goal);
                world.finish(other, vec![other_goal]);
                world.finish(task, Vec::new());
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
                let left_out = [
                    (ContentHash::of(P2), Reply::Forbidden),
                    (ContentHash::of(P4), Reply::Forbidden),
                ];
                assert_eq!(pinned_of(recorded(&world, &left_out, task)), [P1, P3]);
                let others = [
                    (ContentHash::of(P1), Reply::Forbidden),
                    (ContentHash::of(P3), Reply::Forbidden),
                    (ContentHash::of(P4), Reply::Forbidden),
                ];
                let one_input = Limits {
                    inputs: 1,
                    bytes: P2.len(),
                    ..ROOM
                };
                let blobs = world.blobs(&others);
                let case =
                    recorded_with(&world, RowFault::None, &blobs, other, (&ATLAS, &one_input));
                assert_eq!(pinned_of(case), [P2]);
                let wait = || {
                    world
                        .ports
                        .record_store()
                        .get(&Key::Wait(correlation))
                        .expect("a read")
                        .expect("the registered wait")
                };
                let settled = wait();
                world.ports.record_store().advance(1_000);
                let completion = World::arrival("late-completion", P2)
                    .with_correlation_id(correlation)
                    .with_task(task);
                let completion = one(&world.intake(vec![completion]));
                let pending = world.event(completion);
                assert_eq!(
                    (pending.task, pending.status),
                    (Some(task), EventStatus::Pending)
                );
                assert_eq!(pinned(&world, task), [P1, P3]);
                assert_eq!(
                    settle(completion),
                    Ok(SettleOutcome::AlreadySettled(WaitState::Completed))
                );
                let event = world.event(completion);
                assert_eq!(
                    (event.task, event.status),
                    (Some(task), EventStatus::Handled)
                );
                assert_eq!(pinned(&world, task), [P1, P3, P2]);
                assert_eq!(wait(), settled, "the wait and its version stand");
                let world = World::new(seed());
                let goal = one(&world.intake(vec![World::arrival("goal-1", P3)]));
                world.ports.record_store().advance(1_000);
                let task = world.bind(goal);
                let (taken, bound) = (world.event(goal).created_at, world.task(task).created_at);
                assert!(taken < bound, "the goal is older than its task's row");
                world.ports.record_store().advance(1_000);
                let next = World::arrival("step-1", P1).with_task(task);
                let next = one(&world.intake(vec![next]));
                world.finish(task, vec![goal, next]);
                assert_eq!(pinned(&world, task), [P3, P1]);
            }

            #[test]
            fn the_recorder_refuses_each_task_by_its_reason() {
                let world = World::new(seed());
                let never = |payload: &[u8]| [(ContentHash::of(payload), Reply::Forbidden)];
                let pending = world.bind(one(&world.intake(vec![World::arrival("goal-1", P1)])));
                let refused = recorded(&world, &never(P1), pending);
                assert_eq!(refused, Err(RecordError::NotDone(TaskState::Pending)));
                let absent =
                    TaskId::mint(Timestamp::from_millis(7), 7).expect("a time inside the id range");
                assert_eq!(recorded(&world, &[], absent), Err(RecordError::NoTask));
                let unread = world.blobs(&never(P1));
                let get_only =
                    recorded_with(&world, RowFault::GetOnly, &unread, absent, (&ATLAS, &ROOM));
                assert_eq!(get_only, Err(RecordError::NoTask), "no scan is made");
                let empty = world.bind(one(&world.intake(vec![World::arrival("goal-2", P3)])));
                world.finish(empty, Vec::new());
                let refused = recorded(&world, &never(P3), empty);
                assert_eq!(refused, Err(RecordError::NoHandledEvent));
                let goal = one(&world.intake(vec![World::arrival("goal-3", P2)]));
                let running = world.bind(goal);
                let correlation = CorrelationId::mint(Timestamp::from_millis(5), 5);
                let correlation = correlation.expect("a correlation id");
                let deadline = Timestamp::from_millis(9_000_000);
                let wait = WaitRequest::new(
                    correlation,
                    Trigger::CompletionEvent,
                    deadline,
                    CancelRule::WithTask,
                );
                world.step(running, vec![goal], vec![wait], StepEnd::Continue);
                let states = [TaskState::Running, TaskState::Waiting, TaskState::Cancelled];
                for state in states {
                    match state {
                        TaskState::Waiting => {
                            world.step(running, Vec::new(), Vec::new(), StepEnd::Park);
                        }
                        TaskState::Cancelled => {
                            let cancelled = world.kernel.cancel_task(running);
                            cancelled.expect("the cancel commits");
                        }
                        _ => {}
                    }
                    let handled = world.event(goal);
                    assert_eq!(
                        (handled.task, handled.status),
                        (Some(running), EventStatus::Handled)
                    );
                    assert_eq!(world.task(running).state, state);
                    let refused = recorded(&world, &never(P2), running);
                    assert_eq!(refused, Err(RecordError::NotDone(state)));
                }
            }

            #[test]
            fn a_failed_read_a_bad_row_and_a_bad_project_each_end_the_call() {
                let world = World::new(seed());
                let (task, [goal, _]) = two_handled(&world, P1, P3);
                let call = |fault, replies: &[(ContentHash, Reply)], about| {
                    let blobs = world.blobs(replies);
                    recorded_with(&world, fault, &blobs, task, (about, &ROOM))
                };
                let row_down = broken(PortErrorKind::Unavailable, "the task row read fails");
                let scan_lost = broken(PortErrorKind::OutcomeUnknown, "the scan has no answer");
                let blob_refused = broken(PortErrorKind::Refused, "the blob store refuses a cell");
                let get = RowFault::GetFails(row_down.clone());
                assert_eq!(call(get, &[], &ATLAS), Err(RecordError::Port(row_down)));
                let scan = RowFault::ScanFails(scan_lost.clone());
                assert_eq!(call(scan, &[], &ATLAS), Err(RecordError::Port(scan_lost)));
                let blob = [(ContentHash::of(P3), Reply::Broken(blob_refused.clone()))];
                let failed = call(RowFault::None, &blob, &ATLAS);
                assert_eq!(failed, Err(RecordError::Port(blob_refused)));
                let first_down = broken(PortErrorKind::Unavailable, "the first blob read fails");
                let first = [
                    (ContentHash::of(P1), Reply::Broken(first_down.clone())),
                    (ContentHash::of(P3), Reply::Forbidden),
                ];
                let failed = call(RowFault::None, &first, &ATLAS);
                assert_eq!(failed, Err(RecordError::Port(first_down)));
                let quiet = [
                    (ContentHash::of(P1), Reply::Forbidden),
                    (ContentHash::of(P3), Reply::Forbidden),
                ];
                let row = world.task(task);
                let worker = WorkerId::mint(Timestamp::from_millis(9), 9).expect("a worker id");
                let mut held = row.clone();
                (held.lease_holder, held.lease_expires_at) = (Some(worker), None);
                let mut expiring = row.clone();
                let at = Some(Timestamp::from_millis(2_000_000));
                (expiring.lease_holder, expiring.lease_expires_at) = (None, at);
                let other = world.bind(one(&world.intake(vec![World::arrival("goal-9", P2)])));
                let bad = [
                    Record::Task(held),
                    Record::Task(expiring),
                    Record::Task(world.task(other)),
                    Record::Event(world.event(goal)),
                ];
                for record in bad {
                    let refused = call(RowFault::Get(record), &quiet, &ATLAS);
                    assert_eq!(refused, Err(RecordError::BadRow));
                }
                let added = RowFault::ScanAdds(Record::Task(row));
                assert_eq!(call(added, &quiet, &ATLAS), Err(RecordError::BadRow));
                let again = RowFault::ScanAdds(Record::Event(world.event(goal)));
                assert_eq!(call(again, &quiet, &ATLAS), Err(RecordError::BadRow));
                let scanned = world.ports.record_store().scan(RecordKind::Event);
                let scanned = scanned.expect("a scan");
                assert!(scanned.len() > 1, "the scan holds a first and a last event");
                for row in [scanned.first(), scanned.last()] {
                    let row = row.expect("an event").record().clone();
                    let refused = call(RowFault::ScanAdds(row), &quiet, &ATLAS);
                    assert_eq!(refused, Err(RecordError::BadRow));
                }
                let mut pairs = scanned.windows(2);
                let rises = pairs.all(|pair| pair[0].record().key() < pair[1].record().key());
                assert!(rises, "the store's scan rises");
                let reversed = call(RowFault::ScanReversed, &quiet, &ATLAS);
                assert_eq!(reversed, Err(RecordError::BadRow));
                let unfinished = RowFault::Get(Record::Task(world.task(other)));
                let unread = world.blobs(&quiet);
                let refused = recorded_with(&world, unfinished, &unread, other, (&ATLAS, &ROOM));
                assert_eq!(refused, Err(RecordError::NotDone(TaskState::Pending)));
                let project = About {
                    project: "Atlas",
                    ..ATLAS
                };
                let refused = Err(RecordError::Case(Refusal::Value("project")));
                assert_eq!(call(RowFault::Closed, &quiet, &project), refused);
                let quiet = world.blobs(&quiet);
                let pending =
                    recorded_with(&world, RowFault::Closed, &quiet, other, (&project, &ROOM));
                assert_eq!(pending, refused);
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
                assert_eq!(pinned(&world, task), [P3, P1]);
            }

            fn one_call(seed: u64, pair: [&[u8]; 2]) -> (World, TaskId, [EventId; 2]) {
                let world = World::new(seed);
                let goal = one(&world.intake(vec![World::arrival("goal-1", P2)]));
                let task = world.bind(goal);
                world.ports.record_store().advance(1_000);
                let first = World::arrival("step-1", pair[0]).with_task(task);
                let second = World::arrival("step-2", pair[1]).with_task(task);
                let events = world.intake(vec![first, second]);
                let (step_1, step_2) = (world.delivered("step-1"), world.delivered("step-2"));
                let held = [step_1.payload_hash, step_2.payload_hash];
                assert_eq!(
                    held,
                    pair.map(ContentHash::of),
                    "each event holds its arrival"
                );
                assert_eq!(
                    step_1.created_at, step_2.created_at,
                    "one intake call stamps one time"
                );
                assert!(world.event(goal).created_at < step_1.created_at);
                world.finish(task, [vec![goal], events].concat());
                (world, task, [step_1.id, step_2.id])
            }

            #[test]
            fn inputs_of_one_intake_call_stand_in_address_order_in_both_worlds() {
                assert!(H3 < H4, "the address order of the pair");
                assert!(P4 < P3, "the bytes of the pair stand in the other order");
                let seed = seed();
                let (first, first_task, first_ids) = one_call(seed, [P3, P4]);
                let (swapped, swapped_task, swapped_ids) = one_call(seed, [P4, P3]);
                assert_eq!(
                    first_ids, swapped_ids,
                    "the two worlds mint equal event ids"
                );
                assert_eq!(
                    pinned(&first, first_task),
                    [P2, P3, P4],
                    "the pair arrives as P3, P4"
                );
                let pinned = pinned(&swapped, swapped_task);
                assert_eq!(pinned, [P2, P3, P4], "the pair arrives as P4, P3");
                let changed = Err(RecordError::Changed(H3.to_owned()));
                for replies in [Reply::Other, Reply::Forbidden] {
                    let replies = [
                        (ContentHash::of(P3), Reply::Other),
                        (ContentHash::of(P4), replies),
                    ];
                    assert_eq!(recorded(&first, &replies, first_task), changed);
                    assert_eq!(recorded(&swapped, &replies, swapped_task), changed);
                }
                assert!(H1 < H3, "the address order of the goal and its peer");
                for (goal, peer) in [(P3, P1), (P1, P3)] {
                    let world = World::new(seed);
                    let goal = one(&world.intake(vec![World::arrival("goal-1", goal)]));
                    let task = world.bind(goal);
                    let peer = World::arrival("step-1", peer).with_task(task);
                    let peer = one(&world.intake(vec![peer]));
                    let times = (world.event(goal).created_at, world.event(peer).created_at);
                    assert_eq!(times.0, times.1, "two intake calls read one clock value");
                    world.finish(task, vec![goal, peer]);
                    assert_eq!(pinned_of(recorded(&world, &[], task)), [P1, P3]);
                }
            }

            #[test]
            fn two_arrivals_of_equal_payload_give_two_equal_inputs() {
                let (world, task, _) = one_call(seed(), [P1, P1]);
                assert_eq!(pinned(&world, task), [P2, P1, P1]);
            }

            #[test]
            fn the_limits_bound_the_inputs_and_bytes_a_recording_holds() {
                let (world, task, _) = one_call(seed(), [P1, P1]);
                let fits = Limits {
                    text: 0,
                    inputs: 3,
                    bytes: P2.len() + 2 * P1.len(),
                };
                let call = |limits: &Limits, replies: &[(ContentHash, Reply)]| {
                    let blobs = world.blobs(replies);
                    recorded_with(&world, RowFault::None, &blobs, task, (&ATLAS, limits))
                };
                let case = call(&fits, &[]).expect("a case at its limits");
                assert_eq!(case.addresses().collect::<Vec<_>>(), [H2, H1, H1]);
                let all = vec![P2.to_vec(), P1.to_vec(), P1.to_vec()];
                assert_eq!(answer(pin(&case)), Ok(all));
                let never = [
                    (ContentHash::of(P1), Reply::Forbidden),
                    (ContentHash::of(P2), Reply::Forbidden),
                ];
                let inputs = Limits { inputs: 2, ..fits };
                let over = Err(RecordError::Oversize(Oversize::Inputs));
                assert_eq!(call(&inputs, &never), over);
                let last = Limits {
                    bytes: fits.bytes - 1,
                    ..fits
                };
                let over = Err(RecordError::Oversize(Oversize::Bytes));
                assert_eq!(call(&last, &[]), over);
                let first = Limits {
                    bytes: P2.len() - 1,
                    ..fits
                };
                let after = [(ContentHash::of(P1), Reply::Forbidden)];
                assert_eq!(call(&first, &after), over);
                let none = Limits { bytes: 0, ..fits };
                let other = [
                    (ContentHash::of(P2), Reply::Other),
                    (ContentHash::of(P1), Reply::Forbidden),
                ];
                assert_eq!(call(&none, &other), over, "no byte is left for the blob");
                let changed = Err(RecordError::Changed(H2.to_owned()));
                assert_eq!(call(&fits, &other), changed, "the budget holds the blob");
                let missing = [(ContentHash::of(P1), Reply::Missing)];
                let held = Limits {
                    bytes: P2.len(),
                    ..fits
                };
                let case = call(&held, &missing).expect("a missing blob takes no byte");
                assert_eq!(case.addresses().collect::<Vec<_>>(), [H2, H1, H1]);
                let expired = vec![H1.to_owned(), H1.to_owned()];
                assert_eq!(pin(&case), Pin::Unreplayable(expired));
                let missing = [
                    (ContentHash::of(P2), Reply::Missing),
                    (ContentHash::of(P1), Reply::Missing),
                ];
                let case = call(&none, &missing).expect("three missing blobs take no byte");
                let expired = vec![H2.to_owned(), H1.to_owned(), H1.to_owned()];
                assert_eq!(pin(&case), Pin::Unreplayable(expired));
            }

            #[test]
            fn the_recorder_writes_nothing_and_its_case_reads_back() {
                let world = World::new(seed());
                let (task, _) = two_handled(&world, P1, P3);
                let case = recorded(&world, &[], task).expect("a case");
                let about = (
                    case.id().as_str(),
                    case.split(),
                    case.label(),
                    case.project(),
                );
                assert_eq!(about, ("atlas-0003", Split::Dev, Label::Distinct, "atlas"));
                assert_eq!(case.verdict(), None);
                assert!(
                    render(&case).starts_with(r#"{"did":{},"#),
                    "the recorded did is {{}}"
                );
                assert_eq!(case.addresses().collect::<Vec<_>>(), [H1, H3]);
                assert_eq!(answer(pin(&case)), Ok(vec![P1.to_vec(), P3.to_vec()]));
                assert_eq!(read(&render(&case)), Ok(case));
                let other = About {
                    id: "case-0042",
                    split: Split::Holdout,
                    label: Label::Duplicate,
                    project: "memory",
                };
                let blobs = world.blobs(&[]);
                let case = recorded_with(&world, RowFault::None, &blobs, task, (&other, &ROOM));
                let case = case.expect("a case of other names");
                let about = (
                    case.id().as_str(),
                    case.split(),
                    case.label(),
                    case.project(),
                );
                assert_eq!(
                    about,
                    ("case-0042", Split::Holdout, Label::Duplicate, "memory")
                );
                let compartment = world.task(task).compartment;
                assert_eq!(blobs.put(compartment, P2), Ok(ContentHash::of(P2)));
                assert_eq!(blobs.puts(), 1, "the wrapper counts a put");
            }

            #[test]
            fn a_missing_blob_expires_its_input_and_other_bytes_end_the_call() {
                let world = World::new(seed());
                let (task, _) = two_handled(&world, P1, P3);
                let missing = [(ContentHash::of(P3), Reply::Missing)];
                let case = recorded(&world, &missing, task).expect("a case");
                assert_eq!(case.addresses().collect::<Vec<_>>(), [H1, H3]);
                assert_eq!(pin(&case), Pin::Unreplayable(vec![H3.to_owned()]));
                let other = [(ContentHash::of(P3), Reply::Other)];
                let changed = Err(RecordError::Changed(H3.to_owned()));
                assert_eq!(recorded(&world, &other, task), changed);
            }

            #[test]
            fn the_first_input_in_input_order_whose_bytes_changed_ends_the_call() {
                let world = World::new(seed());
                let (task, _) = two_handled(&world, P1, P3);
                let changed = Err(RecordError::Changed(H1.to_owned()));
                let down = broken(PortErrorKind::Unavailable, "the blob store is down");
                for later in [Reply::Broken(down.clone()), Reply::Forbidden] {
                    let replies = [
                        (ContentHash::of(P1), Reply::Other),
                        (ContentHash::of(P3), later),
                    ];
                    assert_eq!(recorded(&world, &replies, task), changed);
                }
                assert!(H1 < H3, "the address order of the two");
                let world = World::new(seed());
                let (task, [older, newer]) = two_handled(&world, P3, P1);
                assert!(world.event(older).created_at < world.event(newer).created_at);
                let changed = Err(RecordError::Changed(H3.to_owned()));
                for later in [Reply::Broken(down.clone()), Reply::Forbidden] {
                    let replies = [
                        (ContentHash::of(P3), Reply::Other),
                        (ContentHash::of(P1), later),
                    ];
                    assert_eq!(recorded(&world, &replies, task), changed);
                }
            }

            #[test]
            fn inputs_of_one_time_and_one_address_stand_with_no_bytes_first() {
                the_tied_pair(World::new(seed()), false);
                the_tied_pair(World::crossed(seed()), true);
            }

            fn the_tied_pair(world: World, crossed: bool) {
                let goal = one(&world.intake(vec![World::arrival("goal-1", P2)]));
                let task = world.bind(goal);
                world.ports.record_store().advance(1_000);
                let here = World::arrival("step-1", P1).with_task(task);
                let here = world.event(one(&world.intake(vec![here])));
                let there = World::arrival("step-1", P1).with_task(task);
                let there = world.event(one(&world.intake_elsewhere(vec![there])));
                assert_eq!(here.created_at, there.created_at, "one clock reading");
                assert_eq!(here.payload_hash, there.payload_hash, "one address");
                let (low, high) = if crossed {
                    (there.compartment, here.compartment)
                } else {
                    (here.compartment, there.compartment)
                };
                assert!(
                    low < high,
                    "ci feeds the higher compartment in the crossed world alone"
                );
                world.finish(task, vec![goal, here.id, there.id]);
                let written = format!(
                    r#"{{"did":{{}},"id":"atlas-0003","inputs":[{{"address":"{H2}","hex":"ff006275696c64"}},{{"address":"{H1}"}},{{"address":"{H1}","text":"build 41 of atlas failed: test login_times_out"}}],"label":"distinct","project":"atlas","split":"dev","v":1}}"#
                );
                let p1 = ContentHash::of(P1);
                let call = |replies: &[_]| {
                    let blobs = world.blobs_in(replies);
                    recorded_with(&world, RowFault::None, &blobs, task, (&ATLAS, &ROOM))
                };
                for missing in [low, high] {
                    let case = call(&[(missing, p1, Reply::Missing)]).expect("a case");
                    assert_eq!(render(&case), written);
                }
                let down = broken(PortErrorKind::Unavailable, "the compartment is down");
                let first = [
                    (low, p1, Reply::Other),
                    (high, p1, Reply::Broken(down.clone())),
                ];
                assert_eq!(call(&first), Err(RecordError::Changed(H1.to_owned())));
                let first = [
                    (low, p1, Reply::Broken(down.clone())),
                    (high, p1, Reply::Forbidden),
                ];
                assert_eq!(call(&first), Err(RecordError::Port(down.clone())));
                let first = [
                    (low, p1, Reply::Broken(down.clone())),
                    (high, p1, Reply::Other),
                ];
                assert_eq!(call(&first), Err(RecordError::Port(down)));
            }

            #[test]
            fn a_done_task_with_no_lease_records_its_case() {
                let world = World::new(seed());
                let (task, _) = two_handled(&world, P1, P3);
                let store = world.ports.record_store();
                let row = store.get(&Key::Task(task)).expect("a read").expect("a row");
                let Record::Task(mut cleared) = row.record().clone() else {
                    panic!("a task row under a task key");
                };
                (cleared.lease_holder, cleared.lease_expires_at) = (None, None);
                assert_eq!(cleared.state, TaskState::Done);
                let put =
                    Transaction::new().put(Record::Task(cleared), Expect::Version(row.version()));
                assert_eq!(store.commit(put), Ok(()), "the row with no lease");
                assert_eq!(pinned(&world, task), [P1, P3]);
            }

            #[test]
            fn an_input_reads_its_blob_in_the_compartment_of_its_event() {
                let world = World::new(seed());
                let goal = one(&world.intake(vec![World::arrival("goal-1", P1)]));
                let task = world.bind(goal);
                world.ports.record_store().advance(1_000);
                let arrival = World::arrival("step-1", P3).with_task(task);
                let next = one(&world.intake_elsewhere(vec![arrival]));
                let compartment = world.task(task).compartment;
                assert_ne!(world.event(next).compartment, compartment);
                let blobs = world.ports.ports().blob_store;
                let held = blobs.get(compartment, &ContentHash::of(P3));
                assert_eq!(held, Ok(None), "the task's compartment lacks P3");
                world.finish(task, vec![goal, next]);
                assert_eq!(world.event(next).status, EventStatus::Handled);
                assert_eq!(pinned(&world, task), [P1, P3]);
            }
        }
    }
}
