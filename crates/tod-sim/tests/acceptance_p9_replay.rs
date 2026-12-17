#[path = "support/eval_world.rs"]
#[allow(
    dead_code,
    reason = "each test binary that mounts the world uses a part of it"
)]
mod eval_world;

mod versions {
    use std::cell::{Cell, RefCell};

    use tod_core::records::ContentHash;
    use tod_sim::eval::case::{Case, CaseId, Label, Pinned, Split, Verdict, hex};
    use tod_sim::eval::version::{Condition, Design, Version};

    pub const H1: &str = "16f40bb4a20aad5ff7f803a69c7a53eb97e5f6b3dea89562db2e7d49d189f61c";
    pub const H2: &str = "aea17f7eb5ecf5d920b56499902fcec6b5ef2e92c00a93cd3f1a1e38d87a5383";
    pub const H3: &str = "830769eee6342a032a27ee66d06dfed7df956b07874e764340fc3f9bb5f4c73e";
    pub const T1: &str = "build 41 of atlas failed: test login_times_out";
    pub const P1: &[u8] = T1.as_bytes();
    pub const P2: &[u8] = &[0xff, 0x00, 0x62, 0x75, 0x69, 0x6c, 0x64];
    pub const T3: &str = "nightly run of cedar: test export_csv fails";
    pub const P3: &[u8] = T3.as_bytes();

    #[derive(Default)]
    pub struct Counting(Cell<u32>);

    impl Counting {
        pub fn calls(&self) -> u32 {
            self.0.get()
        }
    }

    impl Version for Counting {
        fn design(&self) -> Design {
            Design::default()
        }

        fn attempt(&self, _: &Pinned, _: &Condition) -> Option<Verdict> {
            self.0.set(self.0.get() + 1);
            Some(Verdict::New)
        }
    }

    #[derive(Default)]
    pub struct Recording(RefCell<Vec<(Vec<Vec<u8>>, Condition)>>);

    impl Recording {
        pub fn seen(&self) -> Vec<(Vec<Vec<u8>>, Condition)> {
            self.0.borrow().clone()
        }
    }

    impl Version for Recording {
        fn design(&self) -> Design {
            Design::default()
        }

        fn attempt(&self, pinned: &Pinned, memory: &Condition) -> Option<Verdict> {
            let call = (pinned.inputs().to_vec(), memory.clone());
            self.0.borrow_mut().push(call);
            None
        }
    }

    pub fn address(bytes: &[u8]) -> String {
        hex(ContentHash::of(bytes).as_bytes())
    }

    pub fn case(id: &str, inputs: &[&[u8]]) -> Case {
        let id = CaseId::new(id).expect("a valid id");
        let inputs = inputs
            .iter()
            .map(|bytes| (address(bytes), Some(bytes.to_vec())));
        let built = Case::new(
            id,
            Split::Dev,
            Label::Distinct,
            "atlas",
            inputs.collect(),
            None,
        );
        built.expect("a case")
    }

    pub fn sound(id: &str) -> String {
        file(id, &[(H1, Some(T1))])
    }

    pub fn file(id: &str, inputs: &[(&str, Option<&str>)]) -> String {
        let inputs: Vec<String> = inputs
            .iter()
            .map(|(address, text)| match text {
                Some(text) => format!(r#"{{"address": "{address}", "text": "{text}"}}"#),
                None => format!(r#"{{"address": "{address}"}}"#),
            })
            .collect();
        let inputs = inputs.join(", ");
        format!(
            r#"{{"v": 1, "id": "{id}", "split": "dev", "label": "distinct", "project": "atlas", "inputs": [{inputs}], "did": {{}}}}"#
        )
    }
}

mod acceptance {
    mod p9 {
        mod seam {
            use tod_sim::eval::case::{CaseId, Label, Limits, Split, read, render};
            use tod_sim::eval::recorder::record;
            use tod_sim::eval::replay::{Outcome, replay};
            use tod_sim::eval::version::{Condition, DoNothing};
            use tod_sim::seed::read_seed;

            use crate::eval_world::World;
            use crate::versions::{H1, H2, H3, P1, P2, P3, Recording, case};

            fn conditions() -> [Condition; 5] {
                [
                    Condition::Reset,
                    Condition::Frozen(None),
                    Condition::Frozen(Some(b"[]".to_vec())),
                    Condition::Updating(None),
                    Condition::Updating(Some(b"[]".to_vec())),
                ]
            }

            #[test]
            fn a_version_receives_the_pinned_bytes_in_order_and_the_condition() {
                let built = case("atlas-0001", &[P1, P2]);
                let held: Vec<_> = built.addresses().collect();
                assert_eq!(held, [H1, H2], "the companion's addresses");
                for memory in conditions() {
                    let recording = Recording::default();
                    let outcome = replay(&built, &recording, &memory);
                    assert_eq!(outcome, Outcome::Attempted(None));
                    assert_eq!(recording.seen(), [(vec![P1.to_vec(), P2.to_vec()], memory)]);
                }
            }

            #[test]
            fn a_recorded_case_read_back_hands_its_arrivals_in_arrival_order() {
                assert!(H3 > H1, "the addresses oppose the arrivals");
                let world = World::new(read_seed().expect("TOD_SEED reads as a seed"));
                let [goal] = world.intake(vec![World::arrival("goal-1", P3)])[..] else {
                    panic!("one event for one arrival");
                };
                let task = world.bind(goal);
                world.ports.record_store().advance(1_000);
                let step = World::arrival("step-1", P1).with_task(task);
                let [next] = world.intake(vec![step])[..] else {
                    panic!("one event for one arrival");
                };
                world.finish(task, vec![goal, next]);
                let room = Limits {
                    text: usize::MAX,
                    inputs: usize::MAX,
                    bytes: usize::MAX,
                };
                let id = CaseId::new("atlas-0003").expect("a valid id");
                let (store, blobs) = (world.ports.record_store(), world.blobs(&[]));
                let about = (Split::Dev, Label::Distinct);
                let recorded = record(store, &blobs, task, id, about.0, about.1, "atlas", &room);
                let written = render(&recorded.expect("a recorded case"));
                let case = read(&written).expect("the written case reads back");
                let held: Vec<_> = case.addresses().collect();
                assert_eq!(held, [H3, H1], "the arrivals in arrival order");
                for memory in conditions() {
                    let recording = Recording::default();
                    assert_eq!(replay(&case, &recording, &memory), Outcome::Attempted(None));
                    assert_eq!(recording.seen(), [(vec![P3.to_vec(), P1.to_vec()], memory)]);
                }
            }

            #[test]
            fn the_do_nothing_version_states_no_verdict_on_any_row() {
                let (f, g): (&[u8], &[u8]) = (P1, P3);
                let known = [g, b"\n", f].concat();
                let rows: [&[&[u8]]; 4] = [&[b""], &[f], &[f, &known], &[f, f]];
                for inputs in rows {
                    for memory in conditions() {
                        let outcome = replay(&case("atlas-0004", inputs), &DoNothing, &memory);
                        assert_eq!(outcome, Outcome::Attempted(None), "{inputs:?} {memory:?}");
                    }
                }
            }
        }

        mod directory {
            use std::io::ErrorKind;
            use std::path::Path;

            use tod_sim::eval::case::{CaseId, Refusal as CaseRefusal, SetRefusal};
            use tod_sim::eval::replay::{Memory, Refusal, Replayed, directory, read_directory};

            use crate::versions::{Counting, H1, H3, T1, T3, file, sound};

            #[track_caller]
            fn refused(entries: &[(&str, &str)]) -> Refusal {
                let words = [Memory::Reset, Memory::Frozen, Memory::Updating];
                let [reset, frozen, updating] = words.map(|memory| {
                    let counting = Counting::default();
                    let replayed = directory(entries, None, memory, &counting);
                    (replayed, counting.calls())
                });
                assert_eq!(reset.1, 0, "no version runs ahead of a refusal");
                assert_eq!([&frozen, &updating], [&reset, &reset], "under each word");
                reset.0.expect_err("a refusal")
            }

            #[test]
            fn a_directory_with_no_case_gives_zero_counts() {
                for entries in [&[][..], &[("memory.json", "[]"), ("notes.txt", "x")]] {
                    let counting = Counting::default();
                    let replayed = directory(entries, Some(b"[]"), Memory::Frozen, &counting);
                    let expected = Replayed {
                        lines: Vec::new(),
                        cases: 0,
                        judged: 0,
                        unreplayable: 0,
                    };
                    assert_eq!(replayed, Ok(expected), "{entries:?}");
                    assert_eq!(counting.calls(), 0);
                }
            }

            #[test]
            fn a_changed_input_refuses_the_directory_with_its_entry_and_address() {
                let changed = file("b-1", &[(H1, Some("build 42 of atlas failed"))]);
                let entries = [
                    ("b-1.json", changed.as_str()),
                    ("a-0.json", &sound("a-0")),
                    ("memory.json", "[]"),
                ];
                let expected = Refusal::Changed {
                    entry: "b-1.json".to_owned(),
                    address: H1.to_owned(),
                };
                assert_eq!(refused(&entries), expected);
                assert_eq!(
                    expected.to_string(),
                    format!("\"b-1.json\" holds a changed input at \"{H1}\"")
                );
                let expired = file("b-0", &[(H1, Some(T1)), (H3, None)]);
                let behind_an_expired_case = [
                    ("b-1.json", changed.as_str()),
                    ("b-0.json", &expired),
                    ("a-0.json", &sound("a-0")),
                ];
                assert_eq!(refused(&behind_an_expired_case), expected);
                let later = file("c-2", &[(H3, Some("build 42 of atlas failed"))]);
                let two_changed = [
                    ("c-2.json", later.as_str()),
                    ("b-1.json", &changed),
                    ("a-0.json", &sound("a-0")),
                ];
                assert_eq!(refused(&two_changed), expected, "the first in id order");
                let second = file(
                    "b-1",
                    &[(H3, Some(T3)), (H1, Some("build 42 of atlas failed"))],
                );
                let behind_a_sound_input =
                    [("b-1.json", second.as_str()), ("a-0.json", &sound("a-0"))];
                assert_eq!(refused(&behind_a_sound_input), expected);
                assert!(H3 > H1, "the first changed case holds the higher address");
                let (first, last) = (
                    file("b-1", &[(H3, Some("build 42 of atlas failed"))]),
                    file("c-2", &[(H1, Some("build 42 of atlas failed"))]),
                );
                let opposed = [
                    ("c-2.json", last.as_str()),
                    ("b-1.json", &first),
                    ("a-0.json", &sound("a-0")),
                ];
                let expected = Refusal::Changed {
                    entry: "b-1.json".to_owned(),
                    address: H3.to_owned(),
                };
                assert_eq!(refused(&opposed), expected, "the first in id order");
            }

            #[test]
            fn a_file_that_is_no_case_refuses_the_directory_by_its_name() {
                let entries = [("a-0.json", sound("a-0")), ("b-1.json", "{".to_owned())];
                let entries: Vec<_> = entries.iter().map(|(n, t)| (*n, t.as_str())).collect();
                let expected = Refusal::Case("b-1.json".to_owned(), CaseRefusal::Json);
                assert_eq!(refused(&entries), expected);
                assert_eq!(expected.to_string(), r#""b-1.json" is no case: Json"#);
            }

            #[test]
            fn a_file_whose_id_is_not_its_name_refuses_the_directory() {
                let rows = [
                    (
                        "copy.json",
                        "dev-d0",
                        r#""copy.json" holds the case "dev-d0""#,
                    ),
                    ("b.json", "b-1", r#""b.json" holds the case "b-1""#),
                    ("b-1.json", "b", r#""b-1.json" holds the case "b""#),
                ];
                for (name, held, text) in rows {
                    let (first, other) = (sound("a-0"), sound(held));
                    let entries = [("a-0.json", first.as_str()), (name, &other)];
                    let id = CaseId::new(held).expect("a valid id");
                    let expected = Refusal::Name(name.to_owned(), id);
                    assert_eq!(refused(&entries), expected);
                    assert_eq!(expected.to_string(), text);
                }
            }

            #[test]
            fn two_entries_of_one_name_refuse_the_directory_as_no_set() {
                let (first, second) = (sound("a-0"), sound("a-0"));
                let entries = [("a-0.json", first.as_str()), ("a-0.json", &second)];
                let id = CaseId::new("a-0").expect("a valid id");
                let expected = Refusal::Set(SetRefusal::Twice(id));
                assert_eq!(refused(&entries), expected);
                assert_eq!(
                    expected.to_string(),
                    r#"the cases form no set: Twice(CaseId("a-0"))"#
                );
            }

            #[test]
            fn an_absent_path_and_the_empty_path_are_refusals_that_name_the_path() {
                let absent = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/no-cases-here");
                let lookup = std::fs::symlink_metadata(&absent).map_err(|error| error.kind());
                assert_eq!(
                    lookup.err(),
                    Some(ErrorKind::NotFound),
                    "the path is absent"
                );
                for path in [absent.as_path(), Path::new("")] {
                    let counting = Counting::default();
                    let replayed = read_directory(path, Memory::Reset, &counting);
                    let expected = Refusal::Path(path.to_path_buf(), ErrorKind::NotFound);
                    assert_eq!(replayed, Err(expected.clone()));
                    assert!(expected.to_string().starts_with(&format!("{path:?} ")));
                    assert_eq!(counting.calls(), 0);
                }
            }
        }

        mod unreplayable {
            use std::path::Path;

            use tod_sim::eval::replay::{Memory, Replayed, directory, summary};
            use tod_sim::eval::version::Condition;

            use crate::versions::{Counting, H1, H3, P1, P3, Recording, T1, T3, file, sound};

            #[test]
            fn an_expired_case_is_counted_apart_and_reaches_no_version() {
                let expired = file("b-1", &[(H1, Some(T1)), (H3, None)]);
                let expired = expired.replace(r#""did": {}"#, r#""did": {"verdict": "new"}"#);
                assert!(
                    expired.contains(r#""verdict": "new""#),
                    "the expired case holds a recording"
                );
                let (first, last) = (sound("a-0"), file("c-2", &[(H3, Some(T3))]));
                let entries = [
                    ("c-2.json", last.as_str()),
                    ("memory.json", "[]"),
                    ("b-1.json", &expired),
                    ("a-0.json", &first),
                ];
                let counting = Counting::default();
                let replayed = directory(&entries, None, Memory::Reset, &counting);
                let lines = [
                    r#"tod-verdict {"case": "a-0", "verdict": "new"}"#,
                    r#"tod-verdict {"case": "c-2", "verdict": "new"}"#,
                ];
                let expected = Replayed {
                    lines: lines.map(str::to_owned).to_vec(),
                    cases: 3,
                    judged: 2,
                    unreplayable: 1,
                };
                assert_eq!(replayed, Ok(expected));
                assert_eq!(counting.calls(), 2, "the expired case reaches no version");
                let text =
                    replayed.map(|replayed| summary(Path::new("cases"), Memory::Reset, &replayed));
                let literal =
                    r#"eval::replay: dir="cases" memory=reset cases=3 judged=2 unreplayable=1"#;
                assert_eq!(text, Ok(literal.to_owned()));
                let recording = Recording::default();
                let silent = directory(&entries, None, Memory::Reset, &recording);
                let expected = Replayed {
                    lines: Vec::new(),
                    cases: 3,
                    judged: 0,
                    unreplayable: 1,
                };
                assert_eq!(silent, Ok(expected));
                let calls = [P1, P3].map(|bytes| (vec![bytes.to_vec()], Condition::Reset));
                assert_eq!(recording.seen(), calls, "a-0 and then c-2");
                assert!(H3 > H1, "the ids oppose the addresses");
                let (first, last) = (file("a-0", &[(H3, Some(T3))]), sound("c-2"));
                let opposed = [("c-2.json", last.as_str()), ("a-0.json", &first)];
                let recording = Recording::default();
                let replayed = directory(&opposed, None, Memory::Reset, &recording);
                assert_eq!(replayed.map(|replayed| replayed.cases), Ok(2));
                let calls = [P3, P1].map(|bytes| (vec![bytes.to_vec()], Condition::Reset));
                assert_eq!(recording.seen(), calls, "a-0 and then c-2");
            }

            #[test]
            fn the_memory_condition_is_a_function_of_the_word_and_the_file() {
                let (held, empty): (&[u8], &[u8]) = (b"[\"build 7 of atlas failed\"]", b"");
                let rows = [
                    (Memory::Reset, None, Condition::Reset),
                    (
                        Memory::Frozen,
                        Some(held),
                        Condition::Frozen(Some(held.to_vec())),
                    ),
                    (
                        Memory::Updating,
                        Some(held),
                        Condition::Updating(Some(held.to_vec())),
                    ),
                    (Memory::Frozen, None, Condition::Frozen(None)),
                    (Memory::Updating, None, Condition::Updating(None)),
                    (
                        Memory::Frozen,
                        Some(empty),
                        Condition::Frozen(Some(Vec::new())),
                    ),
                    (
                        Memory::Updating,
                        Some(empty),
                        Condition::Updating(Some(Vec::new())),
                    ),
                    (Memory::Reset, Some(held), Condition::Reset),
                ];
                let case = sound("a-0");
                for (memory, bytes, condition) in rows {
                    let recording = Recording::default();
                    let entries = [("a-0.json", case.as_str())];
                    let replayed = directory(&entries, bytes, memory, &recording);
                    let expected = Replayed {
                        lines: Vec::new(),
                        cases: 1,
                        judged: 0,
                        unreplayable: 0,
                    };
                    assert_eq!(replayed, Ok(expected), "{memory:?}");
                    assert_eq!(recording.seen(), [(vec![P1.to_vec()], condition)]);
                }
            }
        }
    }
}
