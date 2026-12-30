#[path = "support/bundle_directory.rs"]
mod bundle_directory;
#[path = "support/comparison_documents.rs"]
mod comparison_documents;
#[path = "support/comparison_part.rs"]
#[allow(dead_code, reason = "the arms read a part of the set's support")]
mod comparison_part;
#[path = "support/eval_world.rs"]
#[allow(dead_code, reason = "one double of the eval world is read")]
mod eval_world;
#[path = "../../tod/tests/p7/hosting.rs"]
mod hosting;
#[path = "../../tod/tests/p7/jobs.rs"]
#[allow(dead_code, reason = "the arms run a part of the mounted world")]
mod jobs;
#[path = "../../tod/tests/p7/peer.rs"]
#[allow(dead_code, reason = "the arms run a part of the mounted world")]
mod peer;
#[path = "../../tod/tests/p7/world.rs"]
#[allow(
    dead_code,
    unexpected_cfgs,
    reason = "the arms run a part of the mounted world"
)]
mod world;

mod comparison {
    use std::collections::{BTreeMap, BTreeSet};
    use std::ffi::OsString;
    use std::path::{Path, PathBuf};
    use std::{env, fs, process};

    use serde_json::{Value, json};
    use tod::triage::route::{Source, route};
    use tod_core::port_error::{PortError, PortErrorKind};
    use tod_core::ports::failure_bundles::finding;
    use tod_core::ports::record_store::{
        Expect, InMemoryRecordStore, Record as Row, RecordKind, RecordStore, Transaction, Versioned,
    };
    use tod_core::records::{
        AlertKind, CompartmentId, ContentHash, Cost, Note, NoteId, PayloadRef, RunId, ScopeId,
        TaskId, Timestamp, TraceEntry, TraceId, TraceKind,
    };
    use tod_kernel::PassKind;
    use tod_sim::comparison::arm::{Decision, Record};
    use tod_sim::comparison::arm::{exact, grouped, handed, lines, stronger};
    use tod_sim::comparison::extract::{extract, key};
    use tod_sim::comparison::reports::{Root, records};
    use tod_sim::comparison::set::{self, Event, Part, read};
    use tod_sim::eval::case::hex;
    use tod_sim::report::Word::{self, Crash, Delay, Skew};

    use crate::bundle_directory::create;
    use crate::comparison_documents::{CASE, apart, delivery, document, event, failed, longest};
    use crate::comparison_documents::{framed, root, sealed, with_rows};
    use crate::comparison_part::{self, development, hash, put};
    use crate::eval_world::{RowFault, Rows};
    use crate::hosting::Script;
    use crate::world::World;

    const NEW: &str = r#"{"act":"new"}"#;
    const DECISION: &str = include_str!(
        "../../../docs/decisions/695-four-arms-answer-one-frozen-event-list-in-one-record-form.md"
    );
    const EMPTY: &[u8] = br#"{"v":1,"reports":[],"facts":[]}"#;

    fn rows(pairs: usize) -> String {
        let row = |nth| format!("\n  i1_c{nth} I1.c: Task {{ id: {nth} }}");
        (1..=pairs).map(row).collect()
    }

    #[test]
    fn the_extract_keeps_its_lines_and_drops_what_follows_the_seed() {
        let told = |seed, detail: &str, words: &[Word]| {
            extract("b1", &failed(CASE, seed, "I2.a", detail, words))
        };
        let head = "build b1\ncase sim::i2::a\nfailure I2.a\n";
        let one = "1 violation(s) at snapshot 7\n  i1_c I1.c, I1.d: Task { note: \"a: b\" }";
        let seven = told(7, one, &[Crash]);
        assert_eq!(seven, format!("{head}at i1_c I1.c, I1.d\nfaults crash\n"));
        assert_eq!(told(u64::MAX, one, &[Crash]), seven);

        let eight: String = (1..=8).map(|nth| format!("at i1_c{nth} I1.c\n")).collect();
        let eight = format!("{head}{eight}faults none\n");
        assert_eq!(told(7, &(rows(3) + &rows(9)), &[]), eight);
        let (alike, shown) = ("y".repeat(48), "y".repeat(46));
        let cut = told(7, &format!("\n  f {alike}1: s\n  f {alike}2: s"), &[]);
        assert_eq!(cut, format!("{head}at f {shown}\nfaults none\n"));

        let (long, most) = ("z".repeat(158), "x".repeat(10_000));
        for (detail, shown) in [
            ("at 40 ms: #12 of 300", "at # ms: ## of #"),
            (&*format!("12{long}\u{e9}tail"), &*format!("#{long}?")),
            (&*most, &most[..160]),
            ("a \"b\" \\ \t\u{7f}\r~", "a \"b\" \\ ???~"),
            ("over\nfaults none", "over"),
            ("over\n   three I1.c: s\n  Upper I1.c: s\n  bare: s", "over"),
            ("Answer quiet.\nAnswer quiet.", "Answer quiet."),
        ] {
            let expected = format!("{head}detail {shown}\nfaults none\n");
            assert_eq!(told(7, detail, &[]), expected);
        }
        let inner = told(7, "over\nwords: crash\ndigest: 00", &[Skew]);
        assert_eq!(inner, format!("{head}detail over\nfaults skew\n"));

        let opening = b"tod-sim: case sim::i2::a failed at seed 7\nfailure: panic: lost \xff\n";
        let ended = "words: skew\nwords, digest and decisions: the panic ended the run\n";
        let long = format!("words: {}\ndigest: 00\n", "w".repeat(100));
        for (rest, faults) in [(ended, "none"), (&*long, &long[7..41])] {
            let text = extract("b 1\n\u{e9}", &[opening, rest.as_bytes()].concat());
            let head = "build b?1???\ncase sim::i2::a\nfailure panic\n";
            assert_eq!(text, format!("{head}detail lost ?\nfaults {faults}\n"));
        }

        let most = extract(&"b".repeat(256), &longest());
        assert_eq!(most.len(), 991);
        let words = ["build ", "case ", "failure ", "at ", "detail ", "faults "];
        for line in most.lines().chain(inner.lines()) {
            assert!(words.iter().any(|word| line.starts_with(word)), "{line}");
        }
        let mut full = failed(CASE, 7, "I2.a", &rows(3_000), &[]);
        full.resize(65_536, b' ');
        assert_eq!(extract("b1", &full), eight);
    }

    #[test]
    fn b_s_key_drops_the_fault_words_and_keeps_the_build() {
        let told = |build, seed, words: &[Word]| {
            extract(build, &failed(CASE, seed, "I2.a", &rows(1), words))
        };
        let one = told("b1", 8, &[Crash]);
        let expected = "build b1\ncase sim::i2::a\nfailure I2.a\nat i1_c1 I1.c\n";
        assert_eq!(key(&one), expected);
        let two = told("b1", 9, &[Crash, Delay]);
        assert_ne!(one, two);
        assert_eq!(key(&two), expected);
        assert_ne!(key(&told("b2", 8, &[Crash])), expected);
    }

    fn said(part: &Part, records: &[Record]) -> String {
        let events = part.manifest.events.iter().map(|event| &event.case);
        assert!(events.eq(records.iter().map(|record| &record.event)));
        let word = |record: &Record| match (record.decision, &record.with) {
            (Decision::Repeat, Some(with)) => with.replace("dev-", "="),
            (decision, None) => format!("{decision:?}").to_lowercase(),
            other => panic!("{other:?}"),
        };
        records.iter().map(word).collect::<Vec<_>>().join(" ")
    }

    fn arms(part: &Part) -> [Vec<Record>; 2] {
        let events = &part.manifest.events;
        [exact(events), grouped(events, &part.evidence)]
    }

    #[test]
    fn each_control_gets_the_label_table_s_answers() {
        for (own_row, second, fourth) in [
            ("3", "=0001", "new"),
            ("2", "new", "=0001"),
            ("none", "=0001", "=0001"),
        ] {
            let part = apart(&development(), own_row);
            let [a, b] = arms(&part).map(|records| said(&part, &records));
            assert_eq!(a, "new new =0001 new new new refused =0001 new");
            let rest = "new new refused =0001 new";
            assert_eq!(b, format!("new {second} =0001 {fourth} {rest}"));
        }
    }

    #[test]
    fn a_rule_arm_names_the_first_earlier_event_of_its_key() {
        let mut laid = development().with("/manifest/events/8/seed", json!("1"));
        for (seed, made) in [("2", true), ("50", false), ("50", true), ("60", false)] {
            let made = made.then_some("repeat");
            laid.push(200, ["b1", seed, "I2.a"], Some("d1"), made);
        }
        let mut part = apart(&laid, "60");
        let held = part.evidence["dev-0013"].clone();
        part.evidence.insert("dev-0007".to_owned(), held);
        let [a, b] = arms(&part).map(|records| said(&part, &records));
        let ends = "new new refused =0001 new =0002";
        assert_eq!(a, format!("new new =0001 new {ends} new =0011 new"));
        assert_eq!(b, format!("new =0001 =0001 =0001 {ends} =0001 =0011 new"));
    }

    fn fixture() -> Option<Part> {
        let root = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../fixtures/triage-comparison/v1"
        );
        let stands = fs::exists(root).expect("the directory's state");
        let files = stands.then(|| set::files(Path::new(root)).expect("the fixture reads"));
        files.map(|files| read(&files, None).expect("a whole part"))
    }

    fn made() -> Part {
        apart(&development(), "3")
    }

    fn parts() -> impl Iterator<Item = Part> {
        [made()].into_iter().chain(fixture())
    }

    #[test]
    #[ignore = "open: fixtures/triage-comparison/v1 comes with ticket 694"]
    fn the_fixture_stands_for_each_case_that_reads_it() {
        assert!(fixture().is_some());
    }

    #[test]
    fn the_stronger_rule_is_b_unless_b_swallows_a_defect_that_a_reports() {
        let letters = ["3", "none"].map(|row| stronger(&apart(&development(), row)));
        assert_eq!(json!(letters), json!(["B", "A"]));

        let Some(part) = fixture() else { return };
        let mut keys: BTreeMap<_, BTreeSet<String>> = BTreeMap::new();
        for (event, label) in part.manifest.events.iter().zip(&part.labels.events) {
            if let Some(defect) = &label.defect {
                let extract = extract(&event.build, &part.evidence[&event.case]);
                let keys = keys.entry(defect).or_default();
                keys.insert(key(&extract).to_owned());
            }
        }
        let whole = keys.values().filter(|keys| keys.len() == 1).count();
        let (split, letter) = (keys.len() - whole, stronger(&part));
        let states = format!(
            "The stronger rule is {letter:?}: B's key holds {whole} defects whole and splits {split}."
        );
        assert!(DECISION.lines().any(|line| line == states), "{states}");
    }

    #[test]
    fn an_arm_s_records_are_equal_bytes_twice_and_beside_the_other_arms() {
        for part in parts() {
            let events = &part.manifest.events;
            let a = lines(&exact(events));
            let b = lines(&grouped(events, &part.evidence));
            assert_eq!(arms(&part).map(|records| lines(&records)), [a, b]);
        }
        let text = lines(&arms(&made())[1]);
        let expected = [
            r#"{"event":"dev-0001","decision":"new","with":null,"cause":null,"elapsed_ms":0,"cost_billionths":0}"#,
            r#"{"event":"dev-0003","decision":"repeat","with":"dev-0001","cause":null,"elapsed_ms":0,"cost_billionths":0}"#,
        ];
        assert!(text.lines().step_by(2).take(2).eq(expected), "{text}");
    }

    fn envelopes(part: &Part) -> Vec<String> {
        let events = part.manifest.events.iter();
        events.map(Event::envelope).collect()
    }

    #[test]
    fn a_changed_evidence_or_labelling_moves_no_record_that_does_not_read_it() {
        let laid = development().with("/manifest/events/1/seed", json!("17"));
        let part = apart(&laid, "3");
        let other = with_rows(&laid, |event| format!("  i9_z I9.{}", event.case));
        let [[a, b], [other_a, other_b]] = [&part, &other].map(arms);
        assert_ne!(b, other_b);
        assert_eq!((a, envelopes(&part)), (other_a, envelopes(&other)));

        let mut again = laid;
        for (pointer, to) in [
            ("events/1/defect", json!("d2")),
            ("events/1/first", json!(true)),
            ("events/1/repeat_ok", json!(false)),
            ("events/3/first", json!(false)),
            ("events/3/repeat_ok", json!(true)),
            ("defects/3/family", json!("f8")),
            ("defects/2/family", json!("f8")),
            ("defects/0/severity", json!("s3")),
            ("defects/3/fix", json!("another fix")),
        ] {
            put(&mut again.0, &format!("/labels/{pointer}"), to);
        }
        let again = apart(&again, "3");
        let document = sealed(document(&part, &[("dev-0001", "new", None, 20, 1)]));
        let [one, two] = [&part, &again].map(|part| {
            let file = handed(part, event(part, "dev-0004"), &document);
            (arms(part), envelopes(part), file.expect("a file"))
        });
        assert_eq!(one, two);
    }

    #[test]
    fn no_file_of_the_comparison_holds_a_word_of_the_crate_s_rules() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/comparison");
        let words = "HashMap,HashSet,thread_local,static mut,Instant,SystemTime,std::thread";
        let texts = texts(&root);
        assert!(texts.contains_key("reports.rs"), "{texts:?}");
        for (name, text) in texts {
            for word in words.split(',').chain(["set_hook", ".lock()", "impl Drop"]) {
                assert!(!text.contains(word), "{name}: {word}");
            }
        }
    }

    #[test]
    fn d_s_file_adds_two_members_to_the_launch_s_three() {
        let part = made();
        let text = |rows: &[_]| sealed(document(&part, rows));
        let one = ("dev-0001", "new", Some("a cause"), 20, 1);
        let again = ("dev-0003", "repeat", Some("dev-0001"), 40, 0);
        let quiet = ("dev-0004", "quiet", None, 50, 1);
        let two = ("dev-0005", "new", None, 60, 1);
        let written = |reported: &[&str]| {
            let launch =
                r#""build":"b1","seed":"18446744073709551615","invariant":"sim::i2::a I6.c, I6.d""#;
            let own = |case: &&str| extract(&event(&part, case).build, &part.evidence[*case]);
            let extract = json!(own(&"dev-0009"));
            let reported = json!(reported.iter().map(own).collect::<Vec<_>>());
            format!(r#"{{{launch},"extract":{extract},"reported":{reported}}}"#)
        };
        let mut held = BTreeMap::from([
            ("C1", text(&[one, two])),
            ("C2", EMPTY.to_vec()),
            ("D1", text(&[one, again, quiet])),
        ]);
        let of = |held: &BTreeMap<_, Vec<u8>>, pass| {
            handed(&part, event(&part, "dev-0009"), &held[pass])
        };
        assert_eq!(of(&held, "D1"), Ok(written(&["dev-0001"])));
        assert_eq!(of(&held, "C2"), Ok(written(&[])));
        for pass in ["C1", "C2", "D2"] {
            held.insert(pass, text(&[quiet, one, two]));
        }
        assert_eq!(of(&held, "D1"), Ok(written(&["dev-0001"])));
        held.insert("D1", text(&[("dev-0001", "new", None, 20, 1), two, again]));
        assert_eq!(of(&held, "D1"), Ok(written(&["dev-0005", "dev-0001"])));
        let malformed = handed(&part, event(&part, "dev-0007"), &held["D1"]);
        assert_eq!(malformed.expect_err("no file").word, "no-file");
        held.insert("D1", b"{}".to_vec());
        assert_eq!(of(&held, "D1").expect_err("no file").word, "document");
    }

    type Failing = (String, Vec<u8>);

    fn reported(held: &[Failing]) -> Value {
        let (mut part, mut rows) = (made(), Vec::new());
        for ((build, text), nth) in held.iter().zip(10..) {
            let case: &str = format!("dev-{nth:04}").leak();
            let mut event = part.manifest.events[0].clone();
            (event.case, event.build) = (case.to_owned(), build.clone());
            part.manifest.events.insert(0, event);
            part.evidence.insert(case.to_owned(), text.clone());
            rows.push((case, "new", None, 20, 1));
        }
        let document = sealed(document(&part, &rows));
        let file = handed(&part, event(&part, "dev-0001"), &document).expect("a file");
        let mut file: Value = serde_json::from_str(&file).expect("one object");
        file["reported"].take()
    }

    #[test]
    fn reported_keeps_the_newest_extracts_within_its_bound() {
        let newest_first = |held: &[Failing]| -> Value {
            let texts = held.iter().rev().map(|(build, text)| extract(build, text));
            texts.collect::<Vec<_>>().into()
        };
        let small = |detail| ("b9".to_owned(), failed(CASE, 7, "I2.a", detail, &[]));
        let longest = |nth| (format!("{nth:0>256}"), longest());
        let many: Vec<Failing> = (0..34).map(longest).collect();
        assert_eq!(reported(&many), newest_first(&many[1..]));
        for (detail, left_out) in [("a \"b\" c", 1), ("a \"b\" cd", 2)] {
            let older = [small("x"), small(detail)];
            let held = [&older[..], &many[1..], &many[1..2]].concat();
            let kept = [&older[..], &many[2..], &many[1..2]].concat();
            assert_eq!(reported(&held), newest_first(&kept[left_out..]));
        }
    }

    #[test]
    fn a_made_document_gives_one_record_an_event() {
        let part = made();
        let rows = [
            ("dev-0004", "new", None, 45, 7),
            ("dev-0003", "repeat", Some("dev-0002"), 30, 0),
            ("dev-0002", "new", Some("a cause"), 90, 5),
            ("dev-0005", "quiet", None, 51, 3),
        ];
        let mut document = document(&part, &rows);
        document["facts"].as_array_mut().expect("a list").reverse();
        let judgment = &mut document["reports"][2]["payload"];
        (judgment["home"], judgment["cited"]) = (json!("tod"), json!(["tod"]));
        document["cutoff"] = json!({"lines": 4, "bytes": 900});
        document["next"] = json!(null);
        let read = records(&part, &sealed(document), &root(&part)).expect("records");
        let words = said(&part, &read);
        assert_eq!(words, "none new =0002 new quiet none refused none none");
        let figures = |one: &Record| (one.elapsed_ms, one.cost_billionths);
        let expected = [(0, 0), (70, 5), (0, 0), (5, 7), (1, 3)].into_iter();
        assert!(read.iter().map(figures).eq(expected.chain([(0, 0); 4])));
        let causes = read.iter().map(|one| one.cause.as_deref().unwrap_or("-"));
        assert_eq!(causes.collect::<String>(), "-a cause-------");
    }

    #[test]
    fn each_fault_of_a_document_is_refused() {
        let part = made();
        let rows = [
            ("dev-0001", "new", None, 20, 1),
            ("dev-0002", "quiet", None, 30, 1),
            ("dev-0003", "repeat", Some("dev-0001"), 40, 0),
        ];
        let sound = document(&part, &rows);
        let (f, r) = (&sound["facts"], &sound["reports"]);
        let loud = hex(r[0]["payload"].to_string().as_bytes()).to_uppercase();
        let spaced = event(&part, "dev-0002").envelope() + " ";
        let [spaced, not_new] = [&*spaced, "dev-0002"].map(|text| json!(hash(text.as_bytes())));
        let [malformed, first] = ["dev-0007", "dev-0001"].map(|case| delivery(&part, case));
        for (word, pointer, to) in [
            ("version", "/v", json!(2)),
            ("document", "/facts/0/at_ms", json!(null)),
            ("document", "/facts/0/cost_billionths", json!(null)),
            ("page", "/next", json!("900.1800.6")),
            ("facts", "/facts", json!([f[0], f[0], f[1], f[2]])),
            ("facts", "/facts/2/key", json!(hash(b"another"))),
            ("time", "/facts/1/at_ms", json!(19)),
            ("judgment", "/reports/0/payload", json!(loud)),
            ("judgment", "/reports/0/payload/verdict", json!("none")),
            ("judgment", "/reports/1/payload/verdict", json!("new")),
            ("judgment", "/reports/2/payload/repeats", json!(null)),
            ("version", "/reports/0/payload/v", json!(2)),
            ("unknown", "/reports/1/payload/delivery/key", json!("x")),
            ("envelope", "/reports/1/payload/delivery/payload", spaced),
            ("malformed", "/reports/1/payload/delivery", malformed),
            ("twice", "/reports/1/payload/delivery", first),
            ("repeats", "/reports/2/payload/repeats/operation", not_new),
            ("no-row", "/reports/1/payload/delivery/event", json!("0")),
        ] {
            let mut document = sound.clone();
            put(&mut document, pointer, to);
            let read = records(&part, &sealed(document), &root(&part));
            assert_eq!(read.expect_err(word).word, word, "{pointer}");
        }
        let mut lacking = sound;
        lacking.as_object_mut().expect("one object").remove("facts");
        let read = records(&part, &sealed(lacking), &root(&part));
        assert_eq!(read.expect_err("no facts").word, "document");
    }

    fn entry(task: u128, nth: u128, cost: u64) -> Row {
        let at = Timestamp::from_millis(50);
        let scope = ScopeId::mint(at, 1).expect("an id");
        Row::TraceEntry(TraceEntry::new(
            TraceId::mint(at, nth).expect("an id"),
            TaskId::mint(at, task).expect("an id"),
            RunId::mint(at, nth).expect("an id"),
            TraceKind::new("model.output").expect("a kind"),
            PayloadRef::Stored(ContentHash::of(b"output")),
            Cost::from_billionths(cost),
            scope,
            CompartmentId::of(scope),
            at,
        ))
    }

    fn put_row(store: &dyn RecordStore, row: Row) {
        let transaction = Transaction::new().put(row, Expect::Absent);
        store.commit(transaction).expect("the row stands");
    }

    #[test]
    fn an_arm_s_cost_counts_each_trace_entry_once() {
        let store = InMemoryRecordStore::new();
        let costs = [(1, 10), (1, 0), (2, 200), (2, 3_000), (3, 40_000)];
        for ((task, cost), nth) in costs.into_iter().zip(1..) {
            put_row(&store, entry(task, nth, cost));
        }
        let part = made();
        let read = Root::read(&store).expect("a root");
        assert_eq!((read.cost_billionths, read.capped), (43_210, false));
        let [one, two] = [("dev-0001", 10), ("dev-0002", 3_200)];
        let rows = [one, two].map(|(case, cost)| (case, "new", None, 30, cost));
        let document = sealed(document(&part, &rows));
        let records = records(&part, &document, &root(&part)).expect("records");
        let sum: u64 = records.iter().map(|record| record.cost_billionths).sum();
        assert_eq!(sum, read.cost_billionths - 40_000);
        let third = (records[2].decision, records[2].cost_billionths);
        assert_eq!(third, (Decision::None, 0));
        put_row(&store, entry(4, 6, u64::MAX));
        assert_eq!(Root::read(&store).map_err(|no| no.word), Err("cost"));
        let fault = RowFault::ScanFails(PortError::new(PortErrorKind::OutcomeUnknown, "lost"));
        let failing = Rows {
            inner: &store,
            fault,
        };
        assert_eq!(Root::read(&failing).map_err(|no| no.word), Err("root"));
    }

    #[test]
    fn a_copy_of_a_stopped_root_gives_its_cost_and_its_cap_s_note() {
        let (part, mut world) = (made(), World::new(7));
        answer(&mut world, event(&part, "dev-0001"), NEW, 0);
        let (played, expected) = (world.ports().record_store, stopped(&world));
        assert!(expected.cost_billionths > 0 && expected.arrivals.len() == 1);
        let stored = world.stored("dev-0001").expect("an event row");
        let (scope, compartment, at) = (stored.scope, stored.compartment, stored.created_at);
        let scratch = scratch("root");
        for kind in [AlertKind::Pause, AlertKind::Budget] {
            let kept = scratch.join(format!("{kind:?}"));
            let copied = kept.with_extension("copy");
            let made = tod::stores::create(&kept).expect("both stores are made");
            for kind in [RecordKind::Scope, RecordKind::Event, RecordKind::TraceEntry] {
                for row in played.scan(kind).expect("the rows") {
                    put_row(&made.records, row.into_record());
                }
            }
            let (id, body) = (NoteId::mint(at, 1), ContentHash::of(kind.text().as_bytes()));
            let note = Note::new(id.expect("an id"), body, scope, compartment, at);
            put_row(&made.records, Row::Note(note));
            drop(made);
            let mut copy = process::Command::new("/bin/cp");
            let copy = copy.arg("-a").args([&kept, &copied]).status();
            assert!(copy.expect("cp runs").success());
            let opened = tod::stores::open_as_found(&copied).expect("the copy opens");
            let mut expected = expected.clone();
            expected.capped = kind == AlertKind::Budget;
            assert_eq!(Root::read(&opened.records), Ok(expected));
        }
        fs::remove_dir_all(scratch).expect("the directory is removed");
    }

    fn served(world: &World) -> Vec<u8> {
        let entries = world.ports().record_store.scan(RecordKind::TraceEntry);
        let (entries, operations) = (entries.expect("the entries"), world.operations());
        let lines = world.writes().into_iter().map(|write| {
            let id = write.operation_id();
            let operation = operations.iter().find(|row| row.id == id).expect("a row");
            let cost = |row: &Versioned| match row.record() {
                Row::TraceEntry(entry) if entry.task == operation.task => entry.cost.billionths(),
                _ => 0,
            };
            let (key, payload) = (hex(id.as_bytes()), json!(hex(write.payload())));
            let at_ms = operation.created_at.as_millis();
            (key, payload, at_ms, entries.iter().map(cost).sum())
        });
        sealed(framed(lines))
    }

    fn answer(world: &mut World, event: &Event, act: &str, late_ms: u64) {
        let (bodies, document) = (vec![b"{}".to_vec()], act.to_owned());
        world.host(Some(Script { bodies, document }));
        world.deliver(&event.envelope());
        world.take_in_held();
        world.step_until(|pass| matches!(pass, PassKind::Claimed | PassKind::Idle));
        world.set_clock(Timestamp::from_millis(world.now().as_millis() + late_ms));
        world.step_to_idle();
    }

    fn stopped(world: &World) -> Root {
        Root::read(&*world.ports().record_store).expect("a root")
    }

    #[test]
    fn the_hosted_course_writes_the_members_that_the_reader_names() {
        let (part, mut world) = (made(), World::new(7));
        for (case, act) in [
            ("dev-0001", r#"{"act":"new","cause":"a lease"}"#),
            ("dev-0002", r#"{"act":"quiet"}"#),
            ("dev-0003", r#"{"act":"quiet"}"#),
        ] {
            answer(&mut world, event(&part, case), act, 0);
        }
        let root = stopped(&world);
        let read = records(&part, &served(&world), &root).expect("records");
        let words = said(&part, &read);
        assert_eq!(words, "new quiet =0001 none none none refused none none");
        assert_eq!(read[0].cause.as_deref(), Some("a lease"));
        let [new, quiet, repeat] = [0, 1, 2].map(|nth: usize| read[nth].cost_billionths);
        assert!(new > 0 && quiet > 0 && repeat == 0, "{read:?}");
        assert_eq!(new + quiet, root.cost_billionths);
    }

    #[test]
    fn an_agent_arm_of_the_hosted_course_gives_equal_bytes_twice() {
        for part in parts() {
            let events = &part.manifest.events;
            let bundle = |event: &Event| event.malformed.is_none();
            let first = events.iter().position(bundle);
            let late_ms = |nth| 1_234 * u64::from(Some(nth) == first);
            let passes = ['C', 'D', 'C', 'D'].map(|arm| {
                let (mut world, mut files) = (World::new(7), Vec::new());
                let mut document = served(&world);
                for (nth, event) in events.iter().enumerate() {
                    if arm == 'D' && bundle(event) {
                        files.push(handed(&part, event, &document).expect("a file"));
                    }
                    answer(&mut world, event, NEW, late_ms(nth));
                    document = served(&world);
                }
                let read = records(&part, &document, &stopped(&world));
                (read.expect("records"), files)
            });
            let [c, d, c_again, d_again] = passes;
            assert_eq!(lines(&c.0), lines(&c_again.0));
            assert_eq!((lines(&d.0), d.1), (lines(&d_again.0), d_again.1));
            assert_eq!(said(&part, &c.0), said(&part, &exact(events)));
            let late = c.0.iter().map(|record| record.elapsed_ms);
            assert!(late.eq((0..events.len()).map(late_ms)));
        }
    }

    #[test]
    fn the_door_routes_each_event_as_the_manifest_says() {
        let long = development().with("/manifest/events/4/build", json!("b".repeat(256)));
        for part in [apart(&long, "3")].into_iter().chain(fixture()) {
            for event in &part.manifest.events {
                let body = event.envelope();
                let routed = route(body.as_bytes()).expect("the door takes the envelope");
                assert_eq!(routed.arrival.key().as_str(), event.case);
                let given = (routed.source, routed.arrival.subjects());
                if event.malformed.is_some() {
                    assert_eq!(given, (Source::Held, &[][..]));
                    continue;
                }
                let invariant = event.invariant().expect("a text");
                let seed = event.seed.parse().expect("a seed");
                let found = finding(&event.build, seed, &invariant).expect("a finding");
                assert_eq!(given, (Source::Triage, &[found][..]));
            }
        }
    }

    const INPUTS: &str = "TOD_COMPARISON_INPUTS";
    const EVENT: &str = "TOD_COMPARISON_EVENT";
    const DOCUMENT: &str = "TOD_COMPARISON_DOCUMENT";
    const HOLDOUT: &str = "TOD_COMPARISON_HOLDOUT";
    const FREEZE: &str = "TOD_COMPARISON_FREEZE";
    const NAMES: [&str; 5] = [INPUTS, EVENT, DOCUMENT, HOLDOUT, FREEZE];

    fn write_inputs(held: &dyn Fn(&str) -> Option<OsString>, dev: &Part) -> Result<(), String> {
        let value = |name| PathBuf::from(held(name).unwrap_or_default());
        let of_holdout = held(HOLDOUT).or(held(FREEZE)).is_some();
        for name in &NAMES[..if of_holdout { 5 } else { 3 }] {
            let path = value(name);
            if *name != EVENT && !(path.is_absolute() && path.exists()) {
                return Err(format!("{name}: no absolute path that stands"));
            }
        }
        let unread = |name| move |error| format!("{name}: {error}");
        let mut part = dev.clone();
        if of_holdout {
            let files = set::files(&value(HOLDOUT)).map_err(unread(HOLDOUT))?;
            let freeze = fs::read(value(FREEZE)).map_err(unread(FREEZE))?;
            let read = read(&files, Some((dev, &freeze)));
            part = read.map_err(|refusal| format!("{HOLDOUT} by {FREEZE}: {refusal:?}"))?;
        }
        let events = &part.manifest.events;
        let named = held(EVENT).unwrap_or_default();
        let bundle = |event: &&Event| event.malformed.is_none() && named == *event.case;
        let event = events.iter().find(bundle);
        let event = event.ok_or(format!("{EVENT}: no bundle event of the part"))?;
        let document = fs::read(value(DOCUMENT)).map_err(unread(DOCUMENT))?;
        let file = handed(&part, event, &document);
        let file = file.map_err(|refusal| format!("{DOCUMENT}: {refusal:?}"))?;
        let envelope = |event: &Event| (format!("{}.envelope.json", event.case), event.envelope());
        let file = (format!("{}.bundle.json", event.case), file);
        for (name, text) in events.iter().map(envelope).chain([file]) {
            fs::write(value(INPUTS).join(name), text).map_err(unread(INPUTS))?;
        }
        Ok(())
    }

    fn texts(root: &Path) -> BTreeMap<String, String> {
        let entries = fs::read_dir(root).expect("a directory").map(|entry| {
            let path = entry.expect("an entry").path();
            let name = path.file_name().expect("a name").to_owned();
            let text = fs::read_to_string(path).expect("a text");
            (name.into_string().expect("a name"), text)
        });
        entries.collect()
    }

    fn scratch(name: &str) -> PathBuf {
        let parent = Path::new(env!("CARGO_TARGET_TMPDIR"));
        create(parent, &format!("comparison-{name}"))
    }

    #[test]
    fn the_host_s_inputs() {
        let own = |name: OsString| name.to_string_lossy().starts_with("TOD_COMPARISON_");
        if env::vars_os().any(|(name, _)| own(name)) {
            let part = fixture().expect("the development part stands");
            return write_inputs(&|name| env::var_os(name), &part).expect("the inputs");
        }
        let part = fixture().unwrap_or_else(made);
        let mut events = part.manifest.events.iter();
        let first = events.find(|event| event.malformed.is_none());
        let (root, first) = (scratch("inputs"), first.expect("a bundle event"));
        let document = root.join("document");
        fs::write(&document, EMPTY).expect("a file");
        let held = |name: &str| match name {
            INPUTS => Some(root.clone().into()),
            EVENT => Some(first.case.clone().into()),
            _ => (name == DOCUMENT).then(|| document.clone().into()),
        };
        write_inputs(&held, &part).expect("the inputs");
        let mut texts = texts(&root);
        fs::remove_dir_all(root).expect("the directory is removed");
        texts.remove("document");
        let file = texts.remove(&format!("{}.bundle.json", first.case));
        assert_eq!(file, handed(&part, first, EMPTY).ok());
        let named = |event: &Event| (format!("{}.envelope.json", event.case), event.envelope());
        assert!(texts.into_iter().eq(part.manifest.events.iter().map(named)));
    }

    #[test]
    fn the_host_s_inputs_name_the_variable_that_fails() {
        let root = scratch("variables");
        let [inputs, holdout, freeze] = [INPUTS, HOLDOUT, FREEZE].map(|name| root.join(name));
        for directory in [&inputs, &holdout.join("cases"), &holdout.join("evidence")] {
            fs::create_dir_all(directory).expect("a directory");
        }
        let files = comparison_part::holdout().files();
        for (path, text) in &files {
            fs::write(holdout.join(path), text).expect("a file");
        }
        fs::write(&freeze, comparison_part::freeze(&files).to_string()).expect("a file");
        fs::write(root.join(DOCUMENT), EMPTY).expect("a file");
        let at = |name: &str| Some(root.join(name).into_os_string());
        let mut whole = BTreeMap::from(NAMES.map(|name| (name, at(name))));
        whole.insert(EVENT, Some("hold-0002".into()));
        let mut faults = vec![
            (EVENT, Some("hold-0007".into())),
            (EVENT, Some("hold-0002/".into())),
            (DOCUMENT, at(FREEZE)),
            (FREEZE, at(DOCUMENT)),
            (HOLDOUT, at(INPUTS)),
        ];
        for name in NAMES {
            let values = [None, Some("".into()), Some("relative".into()), at("absent")];
            faults.extend(values.map(|value| (name, value)));
        }
        let write = |held: &BTreeMap<&str, Option<OsString>>| {
            write_inputs(&|name| held[name].clone(), &made())
        };
        for (name, value) in faults {
            let mut held = whole.clone();
            held.insert(name, value);
            let refusal = write(&held).expect_err(name);
            assert!(refusal.contains(name), "{name}: {refusal}");
            assert!(texts(&inputs).is_empty(), "{refusal}");
        }
        write(&whole).expect("a whole set");
        let own = |name: &String| name.starts_with("hold-");
        assert_eq!(texts(&inputs).into_keys().filter(own).count(), 10);
        fs::remove_dir_all(root).expect("the directory is removed");
    }
}
