#[path = "support/bundle_directory.rs"]
mod bundle_directory;
#[path = "support/comparison_documents.rs"]
mod comparison_documents;
#[path = "support/comparison_part.rs"]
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
    use std::os::unix::fs::symlink;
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
    use tod_sim::comparison::arm::{Decision, Record, exact, grouped, handed, lines, stronger};
    use tod_sim::comparison::extract::{extract, key};
    use tod_sim::comparison::reports::{Root, records};
    use tod_sim::comparison::set::{self, Event, Part, read};
    use tod_sim::eval::case::hex;
    use tod_sim::report::Word::{self, Crash, Delay, Skew};

    use crate::bundle_directory::create;
    use crate::comparison_documents::{CASE, apart, delivery, document, event, failed, longest};
    use crate::comparison_documents::{enveloped, framed, root, sealed, with_rows, with_texts};
    use crate::comparison_part::{self, development, hash, put};
    use crate::eval_world::{RowFault, Rows};
    use crate::hosting::Script;
    use crate::world::World;

    const NEW: &str = r#"{"act":"new"}"#;
    const DECISION: &str = include_str!(
        "../../../docs/decisions/695-four-arms-answer-one-frozen-event-list-in-one-record-form.md"
    );
    const EMPTY: &[u8] = br#"{"v":1,"reports":[],"facts":[],"cutoff":{"lines":0}}"#;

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
        assert_eq!(key(expected), expected);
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
        let part = apart(&laid, "60");
        let mut evidence = part.evidence.clone();
        evidence.insert("dev-0007".to_owned(), evidence["dev-0013"].clone());
        let events = &part.manifest.events;
        let [a, b] = [exact(events), grouped(events, &evidence)].map(|one| said(&part, &one));
        let ends = "new new refused =0001 new =0002";
        assert_eq!(a, format!("new new =0001 new {ends} new =0011 new"));
        assert_eq!(b, format!("new =0001 =0001 =0001 {ends} =0001 =0011 new"));

        let part = made();
        let mut events = part.manifest.events.clone();
        events[2].build = "b9".to_owned();
        events[3].seed = "1".to_owned();
        events[7].failure = Some("I9.a".to_owned());
        let moved = [exact(&events), grouped(&events, &part.evidence)];
        let [a, b] = moved.map(|records| said(&part, &records));
        assert_eq!(a, "new new new =0001 new new refused new new");
        assert_eq!(b, "new =0001 new =0001 new new refused =0001 new");
    }

    fn label(case: &str, defect: &str, first: bool) -> Value {
        json!({"case": case, "defect": defect, "first": first, "repeat_ok": false, "made": null})
    }

    #[test]
    fn b_joins_by_its_rows_in_order_and_the_stronger_rule_by_the_defect() {
        let laid = development().with("/labels/events/1", label("dev-0002", "d4", true));
        let laid = laid.with("/labels/events/8", label("dev-0009", "d2", false));
        let laid = laid.with("/labels/defects/3/family", json!("f1"));
        let laid = laid.with("/manifest/events/8/failure", json!("I2.a"));
        let laid = laid.with("/manifest/events/8/sim_case", json!("sim::i1::a"));
        let plain = with_texts(&laid, []);
        let texts = plain.evidence.keys().enumerate().map(|(nth, case)| {
            let last = ["b0 B: s\n  c", "c B: s\n  b0"][nth / 2 % 2];
            let detail = format!("\n  a B: s\n  {last} B: s");
            (case.clone(), failed(CASE, 7, "I2.a", &detail, &[]))
        });
        let part = with_texts(&laid, texts);
        let [a, b] = arms(&part).map(|records| said(&part, &records));
        assert_eq!(b, "new =0001 =0001 new new new refused =0001 new");
        assert_eq!(a, b.replacen("=0001", "new", 1));
        assert_eq!(json!(stronger(&part).ok()), json!("A"));
    }

    #[test]
    fn the_stronger_rule_reads_a_later_report_of_a_defect() {
        let laid = development().with("/labels/events/1", label("dev-0002", "d4", true));
        let part = apart(&laid.with("/labels/events/8/first", json!(false)), "3");
        assert_eq!(json!(stronger(&part).ok()), json!("B"));
    }

    fn fixture() -> Part {
        let root =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/triage-comparison/v1");
        let files = set::files(&root).expect("the fixture reads");
        read(&files, None).expect("a whole part")
    }

    fn made() -> Part {
        apart(&development(), "3")
    }

    fn parts() -> [Part; 2] {
        [made(), fixture()]
    }

    #[test]
    fn the_stronger_rule_is_b_unless_b_swallows_a_defect_that_a_reports() {
        let letters = ["3", "none"].map(|row| stronger(&apart(&development(), row)).ok());
        assert_eq!(json!(letters), json!(["B", "A"]));
        let files = comparison_part::holdout().files();
        let freeze = comparison_part::freeze(&files).to_string();
        let holdout = read(&files, Some((&made(), freeze.as_bytes()))).expect("a sound pair");
        let refusal = stronger(&holdout).expect_err("a holdout part");
        assert_eq!((refusal.word, &*refusal.place), ("part", "manifest.json"));

        let part = fixture();
        let mut keys: BTreeMap<_, BTreeSet<String>> = BTreeMap::new();
        for (event, label) in part.manifest.events.iter().zip(&part.labels.events) {
            if let Some(defect) = &label.defect {
                let extract = extract(&event.build, &part.evidence[&event.case]);
                let keys = keys.entry(defect).or_default();
                keys.insert(key(&extract).to_owned());
            }
        }
        let whole = keys.values().filter(|keys| keys.len() == 1).count();
        let (split, letter) = (keys.len() - whole, stronger(&part).expect("a letter"));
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
        let [_, text] = arms(&made()).map(|one| lines(&[one[0].clone(), one[2].clone()]));
        let expected = [
            r#"{"event":"dev-0001","decision":"new","with":null,"cause":null,"elapsed_ms":0,"cost_billionths":0}"#,
            r#"{"event":"dev-0003","decision":"repeat","with":"dev-0001","cause":null,"elapsed_ms":0,"cost_billionths":0}"#,
        ];
        assert_eq!(text, expected.join("\n") + "\n");
    }

    fn envelopes(part: &Part) -> Vec<String> {
        part.manifest.events.iter().map(enveloped).collect()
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
        let new = |case, cause, at_ms| (case, "new", cause, at_ms, 1);
        let told = Some("a cause");
        let one = new("dev-0001", told, 20);
        let again = ("dev-0003", "repeat", Some("dev-0001"), 40, 0);
        let quiet = ("dev-0004", "quiet", None, 50, 1);
        let two = new("dev-0005", None, 60);
        let written = |reported: &[&str]| {
            let launch =
                r#""build":"b1","seed":"18446744073709551615","invariant":"sim::i2::a I6.c, I6.d""#;
            let own = |case: &&str| extract(&event(&part, case).build, &part.evidence[*case]);
            let extract = json!(own(&"dev-0009"));
            let reported = json!(reported.iter().map(own).collect::<Vec<_>>());
            format!(r#"{{{launch},"extract":{extract},"reported":{reported}}}"#)
        };
        let mut held = BTreeMap::from([("C2", EMPTY.to_vec()), ("D1", text(&[one, again, quiet]))]);
        let of = |document: &[u8]| handed(&part, event(&part, "dev-0009"), document);
        assert_eq!(of(&held["D1"]), Ok(written(&["dev-0001"])));
        assert_eq!(of(&held["C2"]), Ok(written(&[])));
        for (pass, older, newer) in [("C1", told, None), ("C2", None, told), ("D2", told, told)] {
            let rows = [new("dev-0001", older, 20), new("dev-0005", newer, 60)];
            held.insert(pass, text(&rows));
            assert_eq!(of(&held[pass]), Ok(written(&["dev-0005", "dev-0001"])));
        }
        assert_eq!(of(&held["D1"]), Ok(written(&["dev-0001"])));
        held.insert("D1", text(&[new("dev-0001", None, 20), two, again]));
        assert_eq!(of(&held["D1"]), Ok(written(&["dev-0005", "dev-0001"])));
        let mut foreign = event(&part, "dev-0001").clone();
        foreign.case = "dev-0099".to_owned();
        let refusal = handed(&part, &foreign, EMPTY).expect_err("no text");
        assert_eq!((refusal.word, &*refusal.place), ("no-file", "dev-0099"));
        let malformed = handed(&part, event(&part, "dev-0007"), &held["D1"]);
        assert_eq!(malformed.expect_err("no file").word, "no-file");
        assert_eq!(of(b"{}").expect_err("no file").word, "document");
    }

    #[test]
    fn d_s_file_is_refused_where_its_document_answers_the_event_or_a_later_one() {
        let part = made();
        let row = |case, word| (case, word, None, 90, 1);
        let earlier = ["dev-0004", "dev-0001", "dev-0003", "dev-0002"].map(|case| row(case, "new"));
        let of = |rows: &[_]| {
            let document = sealed(document(&part, rows));
            handed(&part, event(&part, "dev-0005"), &document)
        };
        of(&earlier).expect("a file");
        let [own, later] = ["dev-0005", "dev-0006"];
        for (case, word) in [(own, "new"), (own, "quiet"), (later, "new")] {
            let refusal = of(&[&[row(case, word)], &earlier[..]].concat()).expect_err(case);
            assert_eq!((refusal.word, &*refusal.place), ("ahead", case));
        }
    }

    #[test]
    fn d_s_file_lists_a_reported_extract_that_equals_the_event_s_own() {
        let part = made();
        let document = sealed(document(&part, &[("dev-0001", "new", None, 20, 1)]));
        let file = handed(&part, event(&part, "dev-0003"), &document).expect("a file");
        let file: Value = serde_json::from_str(&file).expect("one object");
        assert_eq!(file["reported"], json!([file["extract"]]));
    }

    type Failing = (String, Vec<u8>);

    fn reported(held: &[Failing]) -> Value {
        let (mut laid, mut texts, mut rows) = (development(), Vec::new(), Vec::new());
        for (nth, (build, text)) in held.iter().enumerate().rev() {
            let told = String::from_utf8_lossy(text);
            let words: Vec<&str> = told.split_whitespace().take(9).collect();
            let (defect, family) = (format!("d1{nth:02}"), format!("f1{nth:02}"));
            let more = json!({"id": defect, "family": family, "kind": "own", "severity": "s1", "fix": "x"});
            let defects = laid.0["labels"]["defects"].as_array_mut();
            defects.expect("a list").push(more);
            let (seed, failure) = ((10 + nth).to_string(), words[8].trim_end_matches(':'));
            laid.push(200, [build, &seed, failure], Some(&defect), None);
            laid.0["manifest"]["events"][9 + texts.len()]["sim_case"] = json!(words[2]);
            let case: &str = format!("dev-{:04}", 10 + texts.len()).leak();
            texts.push((case.to_owned(), text.clone()));
            let (told, nth) = ((nth % 2 == 0).then_some("a"), nth as u64);
            rows.insert(0, (case, "new", told, 100 - nth, nth));
        }
        laid.push(300, ["b1", "77", "I2.a"], Some("d1"), None);
        let part = with_texts(&laid, texts);
        let document = sealed(document(&part, &rows));
        let last = part.manifest.events.last().expect("an event");
        let file = handed(&part, last, &document).expect("a file");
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
            ("dev-0003", "repeat", Some("dev-0002"), 37, 2),
            ("dev-0002", "new", Some("a cause"), 90, 5),
            ("dev-0005", "quiet", None, 51, 3),
        ];
        let [mut document, mut last] = [&rows[..2], &rows[2..]].map(|rows| document(&part, rows));
        document["cutoff"]["lines"] = json!(4);
        last["cutoff"] = document["cutoff"].clone();
        let refusal = records(&part, &sealed(last.clone()), &root(&part)).expect_err("a last page");
        assert_eq!((refusal.word, &*refusal.place), ("page", "cutoff"));
        for list in ["reports", "facts"] {
            let more = last[list].as_array_mut().expect("a list");
            document[list].as_array_mut().expect("a list").append(more);
        }
        document["facts"].as_array_mut().expect("a list").reverse();
        let judgment = &mut document["reports"][2]["payload"];
        (judgment["home"], judgment["cited"]) = (json!("tod"), json!(["tod"]));
        document["next"] = json!(null);
        let read = records(&part, &sealed(document), &root(&part)).expect("records");
        let words = said(&part, &read);
        assert_eq!(words, "none new =0002 new quiet none refused none none");
        let figures = |one: &Record| (one.elapsed_ms, one.cost_billionths);
        let expected = [(0, 0), (70, 5), (7, 2), (5, 7), (1, 3)].into_iter();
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
        let told = |line: &Value| hex(line["payload"].to_string().as_bytes());
        let mut changed = sound.clone();
        changed["reports"][0]["payload"]["suspected_cause"] = json!("b");
        let [loud, edited] = [told(&r[0]).to_uppercase(), told(&changed["reports"][0])];
        let unhashed = json!({"key": r[1]["key"], "payload": told(&r[1])});
        let changed = records(&part, &sealed(changed), &root(&part)).expect("records");
        assert_eq!(changed[0].cause.as_deref(), Some("b"));
        let spaced = enveloped(event(&part, "dev-0002")) + " ";
        let [spaced, not_new] = [&*spaced, "dev-0002"].map(|text| json!(hash(text.as_bytes())));
        let [malformed, first] = ["dev-0007", "dev-0001"].map(|case| delivery(&part, case));
        let other_row = first["event"].clone();
        let places = "document - - next facts @1 @2 @1 @1 @2 @1 @2 @3 @1 x @2 @7 @2 @1 @3 @2";
        let places = places.replace('@', "dev-000");
        let faults = [
            ("version", "/v", json!(2)),
            ("document", "/facts/0/at_ms", json!(null)),
            ("document", "/facts/0/cost_billionths", json!(null)),
            ("page", "/next", json!("900.1800.6")),
            ("facts", "/facts", json!([f[0], f[0], f[1], f[2]])),
            ("facts", "/reports/2/key", f[0]["key"].clone()),
            ("early", "/facts/1/at_ms", json!(19)),
            ("judgment", "/reports/0/payload", json!(loud)),
            ("judgment", "/reports/0/payload", json!(edited)),
            ("judgment", "/reports/1", unhashed),
            ("judgment", "/reports/0/payload/verdict", json!("none")),
            ("judgment", "/reports/1/payload/verdict", json!("new")),
            ("judgment", "/reports/2/payload/repeats", json!(null)),
            ("version", "/reports/0/payload/v", json!(2)),
            ("unknown", "/reports/1/payload/delivery/key", json!("x")),
            ("envelope", "/reports/1/payload/delivery/payload", spaced),
            ("malformed", "/reports/1/payload/delivery", malformed),
            ("no-row", "/reports/1/payload/delivery/event", other_row),
            ("twice", "/reports/2/payload/delivery", first),
            ("repeats", "/reports/2/payload/repeats/operation", not_new),
            ("no-row", "/reports/1/payload/delivery/event", json!("0")),
        ];
        for ((word, pointer, to), at) in faults.into_iter().zip(places.split(' ')) {
            let mut document = sound.clone();
            put(&mut document, pointer, to);
            let document = sealed(document);
            let refusal = records(&part, &document, &root(&part)).expect_err(pointer);
            let of_d = (!["no-row", "early"].contains(&word)).then(|| refusal.clone());
            let file = handed(&part, event(&part, "dev-0004"), &document);
            assert_eq!(file.err(), of_d, "{pointer}");
            let at = [at.to_owned(), hash(at.as_bytes())].contains(&refusal.place);
            assert_eq!((refusal.word, at), (word, word != "document"), "{pointer}");
        }
        for (member, word) in [("facts", "document"), ("cutoff", "page")] {
            let mut lacking = sound.clone();
            lacking.as_object_mut().expect("one object").remove(member);
            let read = records(&part, &sealed(lacking), &root(&part));
            assert_eq!(read.expect_err(member).word, word);
        }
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
    fn an_arm_s_cost_holds_an_equal_charge_a_fault_and_another_scope() {
        let store = InMemoryRecordStore::new();
        put_row(&store, entry(1, 1, 7));
        if let Row::TraceEntry(mut row) = entry(1, 2, 7) {
            row.kind = TraceKind::new("fault").expect("a kind");
            row.scope = ScopeId::mint(row.created_at, 2).expect("an id");
            put_row(&store, Row::TraceEntry(row));
        }
        assert_eq!(Root::read(&store).map(|root| root.cost_billionths), Ok(14));
    }

    #[test]
    fn a_copy_of_a_stopped_root_gives_its_cost_and_its_cap_s_note() {
        let (part, mut world) = (made(), World::new(7));
        answer(&mut world, event(&part, "dev-0001"), NEW, 0);
        let expected = Root::read(&*world.ports().record_store).expect("a root");
        assert!(expected.cost_billionths > 0 && expected.arrivals.len() == 1);
        let row = world.stored("dev-0001").expect("an event row");
        let scratch = scratch("root");
        for kind in [AlertKind::Pause, AlertKind::Budget] {
            let kept = scratch.join(format!("{kind:?}"));
            let copied = kept.with_extension("copy");
            let made = tod::stores::create(&kept).expect("both stores are made");
            for kind in [RecordKind::Scope, RecordKind::Event, RecordKind::TraceEntry] {
                for row in world.ports().record_store.scan(kind).expect("the rows") {
                    put_row(&made.records, row.into_record());
                }
            }
            for (nth, kind) in (1..).zip([AlertKind::Pause, kind, AlertKind::Pause]) {
                let id = NoteId::mint(row.created_at, nth).expect("an id");
                let body = ContentHash::of(kind.text().as_bytes());
                let note = Note::new(id, body, row.scope, row.compartment, row.created_at);
                put_row(&made.records, Row::Note(note));
            }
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
            let told = hash(write.payload());
            let at_ms = operation.created_at.as_millis();
            (key, payload, told, at_ms, entries.iter().map(cost).sum())
        });
        sealed(framed(lines))
    }

    fn answer(world: &mut World, event: &Event, act: &str, late_ms: u64) {
        let (bodies, document) = (vec![b"{}".to_vec()], act.to_owned());
        world.host(Some(Script { bodies, document }));
        world.deliver(&enveloped(event));
        world.take_in_held();
        world.step_until(|pass| matches!(pass, PassKind::Claimed | PassKind::Idle));
        world.set_clock(Timestamp::from_millis(world.now().as_millis() + late_ms));
        world.step_to_idle();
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
        let root = Root::read(&*world.ports().record_store).expect("a root");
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
            let late_ms = |nth| u64::from(bundle(&events[nth])) * (1_234 + nth as u64);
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
                let root = Root::read(&*world.ports().record_store).expect("a root");
                let read = records(&part, &document, &root);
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
        for part in [apart(&long, "3"), fixture()] {
            for event in &part.manifest.events {
                let body = enveloped(event);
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
        let joined: &[&str] = if of_holdout { &[HOLDOUT, FREEZE] } else { &[] };
        for name in [INPUTS, DOCUMENT].iter().chain(joined) {
            if !(value(name).is_absolute() && value(name).exists()) {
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
        let envelope = |event: &Event| (format!("{}.envelope.json", event.case), enveloped(event));
        let file = (format!("{}.bundle.json", event.case), file);
        let bundles = events.iter().filter(|event| event.malformed.is_none());
        let bundles = bundles.map(|event| format!("{}.bundle.json", event.case));
        let envelopes = events.iter().map(|event| envelope(event).0);
        let own: Vec<_> = envelopes.chain(bundles).collect();
        for entry in fs::read_dir(value(INPUTS)).map_err(unread(INPUTS))? {
            let entry = entry.map_err(unread(INPUTS))?;
            let plain = entry.file_type().map_err(unread(INPUTS))?.is_file();
            if !(plain && own.iter().any(|name| entry.file_name() == **name)) {
                return Err(format!("{INPUTS}: {entry:?} is no file of the part"));
            }
        }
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
            return write_inputs(&|name| env::var_os(name), &fixture()).expect("the inputs");
        }
        for part in parts() {
            let mut events = part.manifest.events.iter();
            let first = events.find(|event| event.malformed.is_none());
            let (root, first) = (scratch("inputs"), first.expect("a bundle event"));
            let [inputs, document] = ["inputs", "document"].map(|name| root.join(name));
            fs::create_dir(&inputs).expect("a directory");
            fs::write(&document, EMPTY).expect("a file");
            let held = |name: &str| match name {
                INPUTS => Some(inputs.clone().into()),
                EVENT => Some(first.case.clone().into()),
                _ => (name == DOCUMENT).then(|| document.clone().into()),
            };
            write_inputs(&held, &part).expect("the inputs");
            let mut texts = texts(&inputs);
            fs::remove_dir_all(root).expect("the directory is removed");
            let file = texts.remove(&format!("{}.bundle.json", first.case));
            assert_eq!(file, handed(&part, first, EMPTY).ok());
            let named = |event: &Event| (format!("{}.envelope.json", event.case), enveloped(event));
            assert!(texts.into_iter().eq(part.manifest.events.iter().map(named)));
        }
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
            (EVENT, Some("hold-0007".into()), "no bundle event"),
            (EVENT, Some("hold-0002/".into()), "no bundle event"),
            (DOCUMENT, at(FREEZE), "document"),
            (FREEZE, at(DOCUMENT), "freeze"),
            (HOLDOUT, at(INPUTS), "os error"),
        ];
        for name in NAMES {
            let text = ["no absolute path", "no bundle event"][usize::from(name == EVENT)];
            let [blank, file] = ["", "Cargo.toml"].map(|text| Some(OsString::from(text)));
            let values = [None, blank, file, at("absent")];
            faults.extend(values.map(|value| (name, value, text)));
        }
        let write = |held: &BTreeMap<&str, Option<OsString>>| {
            write_inputs(&|name| held[name].clone(), &made())
        };
        for (name, value, text) in faults {
            let mut held = whole.clone();
            held.insert(name, value);
            let refusal = write(&held).expect_err(name);
            assert!(refusal.contains(name) && refusal.contains(text));
            assert!(texts(&inputs).is_empty(), "{refusal}");
        }
        let target = root.join(DOCUMENT);
        for name in "dev-0001.envelope hold-0007.bundle hold-0001.envelope".split(' ') {
            let (name, link) = (format!("{name}.json"), name.starts_with("hold-0001"));
            let lay = |entry| match link {
                true => symlink(&target, entry),
                false => fs::hard_link(&target, entry),
            };
            lay(inputs.join(&name)).expect("an entry");
            let refusal = write(&whole).expect_err(&name);
            assert!(refusal.contains(INPUTS) && refusal.contains(&name));
            fs::remove_file(inputs.join(&name)).expect("the entry is removed");
            assert!(texts(&inputs).is_empty(), "{refusal}");
            assert_eq!(fs::read(&target).expect("the target"), EMPTY);
        }
        write(&whole).expect("a whole set");
        whole.insert(EVENT, Some("hold-0003".into()));
        write(&whole).expect("the next event of the pass");
        let texts = texts(&inputs);
        assert!(texts.len() == 11 && texts.keys().all(|name| name.starts_with("hold-")));
        assert!(texts["hold-0002.bundle.json"].contains(r#""seed":"2""#));
        fs::remove_dir_all(root).expect("the directory is removed");
    }
}
