#[path = "support/bundle_directory.rs"]
mod bundle_directory;
#[path = "support/comparison_documents.rs"]
#[allow(dead_code, reason = "the table reads a part of the arms' support")]
mod comparison_documents;
#[path = "support/comparison_part.rs"]
#[allow(dead_code, reason = "the scores read a part of the set's support")]
mod comparison_part;

mod comparison {
    use std::collections::{BTreeMap, BTreeSet};
    use std::ffi::OsString;
    use std::fmt::Debug;
    use std::io::Write;
    use std::os::unix::fs::symlink;
    use std::panic::{AssertUnwindSafe, catch_unwind};
    use std::path::{Path, PathBuf};
    use std::process::Command;
    use std::{env, fs, io, iter, process};

    use serde_json::{Value, json};
    use tod::serve::{host::HostFns, setup::every_main_file};
    use tod::stores::{create as create_stores, lock, open_as_found};
    use tod_core::ports::record_store::{Expect, Record as Stored, RecordStore, Transaction};
    use tod_core::ports::record_store::{InMemoryRecordStore, RecordKind};
    use tod_core::records::TaskState::{self, Cancelled, Done};
    use tod_core::records::{self as kept, AlertKind, CompartmentId, ContentHash, ScopeId};
    use tod_sim::comparison::arm::{Decision, Record, Rule, exact, grouped, lines, stronger};
    use tod_sim::comparison::labels::Defect;
    use tod_sim::comparison::labels::Severity::{S1, S2};
    use tod_sim::comparison::marks::{Export, Marks, export};
    use tod_sim::comparison::paired::{Paired, is_rare, ratio_holds};
    use tod_sim::comparison::reports::{Root, records};
    use tod_sim::comparison::scores::{Scores, scores};
    use tod_sim::comparison::set::{Event, Files, Part, Refusal, files, read};
    use tod_sim::comparison::table::{Facts, Inputs, Lines, OnMiss, Pass, Reading, Run};
    use tod_sim::comparison::table::{gate, nearest_rank, part_line, pass_reading};
    use tod_sim::comparison::table::{review_minutes, run_reading};

    use crate::bundle_directory::create;
    use crate::comparison_documents::{delivery, document, enveloped, root, sealed};
    use crate::comparison_part::{self, Laid, development, freeze, hash, put};

    fn part(laid: &Laid) -> Part {
        read(&laid.files(), None).expect("a sound part")
    }

    fn fixture() -> Part {
        let root =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/triage-comparison/v1");
        read(&files(&root).expect("the fixture reads"), None).expect("a whole part")
    }

    /// `new+40=lease` answers `new` after 40 ms with the cause `lease`, and an event past the last word reads `none`.
    fn answers(part: &Part, words: &str) -> Vec<Record> {
        let mut words = words.split(' ');
        let answer = |event: &Event| {
            let word = words.next().unwrap_or("none");
            let (word, cause) = word.split_once('=').unwrap_or((word, ""));
            let (word, elapsed) = word.split_once('+').unwrap_or((word, "0"));
            Record {
                event: event.case.clone(),
                decision: serde_json::from_value(json!(word)).expect("a decision"),
                with: None,
                cause: (!cause.is_empty()).then(|| cause.to_owned()),
                elapsed_ms: elapsed.parse().expect("a time"),
                cost_billionths: 0,
            }
        };
        part.manifest.events.iter().map(answer).collect()
    }

    fn rule_arms(part: &Part) -> [Vec<Record>; 2] {
        let events = &part.manifest.events;
        [exact(events), grouped(events, &part.evidence)]
    }

    fn kinds(part: &Part, records: &[Record]) -> String {
        let scores = scores(part, records, 0).expect("scores");
        let words = scores.rows.iter().map(|(row, score)| {
            let word = score.map_or("-".to_owned(), |score| format!("{score:?}").to_lowercase());
            let own: &[&str] = match row.record.decision {
                Decision::New => &["false", "useful", "redundant"],
                Decision::Repeat | Decision::Quiet => &["right", "wrong"],
                Decision::None | Decision::Refused => &["-"],
            };
            assert!(own.contains(&&*word), "{word} of {:?}", row.record);
            word
        });
        words.collect::<Vec<_>>().join(" ")
    }

    #[test]
    fn each_cell_of_a_decision_and_a_state_has_one_kind() {
        let part = part(&development());
        for (event, expected) in [
            (6, "false right right - -"),
            (9, "useful wrong wrong - -"),
            (3, "redundant right right - -"),
            (2, "useful right right - -"),
        ] {
            let cells = ["new", "repeat", "quiet", "none", "refused"].map(|decision| {
                let mut words = ["none"; 9];
                (words[0], words[event - 1]) = ("new", decision);
                let kinds = kinds(&part, &answers(&part, &words.join(" ")));
                kinds.split(' ').nth(event - 1).expect("a word").to_owned()
            });
            assert_eq!(cells.join(" "), expected, "event {event}");
        }
        let reported = kinds(&part, &answers(&part, "quiet new new"));
        assert_eq!(reported, "wrong useful redundant - - - - - -");
        let quiet = kinds(&part, &answers(&part, "quiet quiet repeat new quiet"));
        assert_eq!(quiet, "wrong wrong wrong useful wrong - - - -");
        let [a, b] = rule_arms(&part).map(|records| kinds(&part, &records));
        assert_eq!(a, "useful useful right useful useful false - right useful");
        assert_eq!(b, "useful right right wrong useful false - right useful");

        let whole = answers(&part, "new");
        let mut swapped = whole.clone();
        swapped.swap(7, 8);
        for records in [&swapped[..], &whole[..7]] {
            let scored = scores(&part, records, 0).err();
            let exported = export(&part, &[&whole, records]).err();
            for refusal in [scored, exported] {
                let refusal = refusal.expect("another list");
                assert_eq!((refusal.word, &*refusal.place), ("records", "records"));
            }
        }
    }

    #[test]
    fn two_events_of_one_time_and_a_sum_at_its_end_are_judged() {
        let laid = development().with("/manifest/events/1/at_ms", json!(10));
        let part = part(&laid.with("/labels/events/2/repeat_ok", json!(true)));
        let read = ["new quiet new", "quiet new new"].map(|own| kinds(&part, &answers(&part, own)));
        let own = ["useful right useful", "wrong useful useful"];
        assert_eq!(read, own.map(|own| own.to_owned() + " - - - - - -"));
        assert!(outcomes(&part, &format!("new+{}", u64::MAX - 10)).is_ok());
        assert!(outcomes(&part, &format!("new new+{}", u64::MAX)).is_err());
    }

    fn outcomes(part: &Part, words: &str) -> Result<String, Refusal> {
        let records = answers(part, words);
        let scores = scores(part, &records, 100)?;
        let words = scores.defects.iter().map(|one| {
            let time_ms = one.time_ms.map(|time_ms| time_ms.to_string());
            format!("{:?}{}", one.outcome, time_ms.unwrap_or_default())
        });
        let words = words.collect::<Vec<_>>().join(" ");
        assert_eq!(scores.recall(), words.matches("Found").count());
        Ok(words)
    }

    #[test]
    fn a_defect_is_found_late_or_missed_by_its_time() {
        let laid = Laid::sound("dev", 40, ["f1", "f2", "f3"]);
        let part = part(&laid.with("/manifest/events/0/at_ms", json!(0)));
        for (words, expected) in [
            ("quiet new+40", "Found100 Missed Missed Missed"),
            ("quiet new+41", "Late101 Missed Missed Missed"),
            ("new+61 repeat", "Found61 Missed Missed Missed"),
            ("new+10 new", "Found10 Missed Missed Missed"),
            ("new+150 new+30 new", "Found70 Missed Missed Missed"),
            (
                "none none none new+100 new+101",
                "Missed Found100 Late101 Missed",
            ),
        ] {
            assert_eq!(outcomes(&part, words).as_deref(), Ok(expected), "{words}");
        }
        let late = kinds(&part, &answers(&part, "new+61 repeat"));
        assert_eq!(late, "useful right - - - - - - -");
        let refusal = outcomes(&part, &format!("quiet new+{}", u64::MAX));
        let refusal = refusal.expect_err("a sum past a u64");
        assert_eq!((refusal.word, &*refusal.place), ("overflow", "dev-0002"));
    }

    fn texts(export: &Export<'_>) -> [String; 2] {
        [export.reports_text(), export.causes_text()]
    }

    fn marked(export: &Export<'_>, favors: impl Fn(&Value, &str) -> bool) -> Value {
        let [reports, causes] = texts(export);
        let mut marks = Vec::new();
        for (text, list, words) in [
            (reports, "reports", ["not-actionable", "actionable"]),
            (causes, "causes", ["unsupported", "supported"]),
        ] {
            let items: Value = serde_json::from_str(&text).expect("one object");
            for item in items[list].as_array().expect("a list") {
                for family in ["a", "b"] {
                    let mark = words[usize::from(favors(item, family))];
                    marks.push(json!({"item": item["item"], "family": family, "mark": mark}));
                }
            }
        }
        json!({"v": 1, "marks": marks})
    }

    fn intake(export: &Export<'_>, marks: &Value) -> Result<Marks, Refusal> {
        Marks::read(export, marks.to_string().as_bytes())
    }

    fn misses<'a>(
        part: &'a Part,
        records: &'a [Record],
        rule: &Scores<'_>,
    ) -> [Vec<&'a Defect>; 3] {
        let arm = scores(part, records, 100).expect("scores");
        let (s1, both) = (arm.critical_misses(&[S1]), arm.critical_misses(&[S1, S2]));
        [s1, both, arm.new_critical_misses(&[S1], rule)]
    }

    #[test]
    fn a_critical_miss_and_an_accepted_defect_read_their_lists() {
        let laid = development().with("/labels/defects/1/severity", json!("s2"));
        let laid = laid.with("/labels/defects/3/severity", json!("s3"));
        let part = part(&laid.with("/labels/events/2/repeat_ok", json!(true)));
        let ids = |defects: Vec<&Defect>| defects.iter().map(|one| &*one.id).collect::<String>();
        let rule = answers(&part, "new+101 none none new new");
        let rule = scores(&part, &rule, 100).expect("scores");
        for (words, expected) in [
            ("new none none none new", ["", "d2", ""]),
            ("none", ["d1d3", "d1d2d3", "d3"]),
            ("new none none new new+101", ["d3", "d3", "d3"]),
        ] {
            let records = answers(&part, words);
            assert_eq!(misses(&part, &records, &rule).map(ids), expected, "{words}");
        }

        let records = answers(&part, "quiet new+15 new");
        let export = export(&part, &[&records]).expect("an export");
        for (first, later, accepted) in [("ab", "", 1), ("", "ab", 0), ("a", "ab", 0)] {
            let marks = marked(&export, |item, family| {
                let is_first = item["bundle"]["seed"] == "2";
                (if is_first { first } else { later }).contains(family)
            });
            let marks = intake(&export, &marks).expect("the marks");
            for (deadline_ms, accepted) in [(20, accepted), (19, 0)] {
                let scores = scores(&part, &records, deadline_ms).expect("scores");
                assert_eq!(marks.accepted(&scores), accepted, "{first} {later}");
            }
        }
    }

    #[test]
    fn a_critical_miss_is_new_only_where_the_rule_found_the_defect() {
        let part = part(&development().with("/labels/defects/1/severity", json!("s2")));
        let [r, x] = ["new none none none new", "none"].map(|words| answers(&part, words));
        let [r, x] = [&r, &x].map(|list| scores(&part, list, 100).expect("scores"));
        let [new, s2] = [x.new_critical_misses(&[S1], &r), x.critical_misses(&[S2])];
        assert_eq!((r.recall(), new.len(), s2.len()), (2, 2, 1));
    }

    #[test]
    fn the_export_has_equal_bytes_for_every_order_of_the_arms_and_passes() {
        let one = "new=lease quiet none new=lease new none none none new=clock";
        every_order_gives_equal_bytes(&part(&development()), one);
        every_order_gives_equal_bytes(&fixture(), &format!("{one} new"));
    }

    fn every_order_gives_equal_bytes(part: &Part, one: &str) {
        let [a, b] = rule_arms(part);
        let two = "quiet new none new=clock none none none none new=clock";
        let passes = [a, b, answers(part, one), answers(part, two)];
        let read = |order: [usize; 4]| {
            let arms = order.map(|nth| &*passes[nth]);
            texts(&export(part, &arms).expect("an export"))
        };
        let both = read([0, 1, 2, 3]);
        let orders = (0..256).map(|nth| [nth / 64, nth / 16 % 4, nth / 4 % 4, nth % 4]);
        let orders = orders.filter(|order| BTreeSet::from(*order).len() == 4);
        assert_eq!(orders.clone().count(), 24);
        for order in orders {
            assert_eq!(read(order), both, "{order:?}");
        }

        let items: Value = serde_json::from_str(&both[0]).expect("one object");
        let place = |item: &Value| {
            let [build, seed] = ["build", "seed"].map(|key| &item["bundle"][key]);
            let mut events = part.manifest.events.iter();
            events.position(|event| *build == *event.build && *seed == *event.seed)
        };
        let items = items["reports"].as_array().expect("a list").iter();
        let places: Vec<usize> = items.map(|item| place(item).expect("an event")).collect();
        for records in &passes {
            let own = |place: &&usize| records[**place].decision == Decision::New;
            assert!(!places.iter().filter(own).is_sorted(), "{places:?}");
        }
    }

    #[test]
    fn every_report_maps_to_one_item_that_names_no_arm() {
        let planted = json!({"id": "d2", "family": "f2", "kind": "planted", "severity": "s2",
            "fix": "a read takes one clock"});
        let part = part(&development().with("/labels/defects/1", planted));
        let arms = [
            "new new none none quiet none refused none repeat",
            "none new none new new",
            "none none none new=clock",
            "none none none new=a\"lease\"\nends",
            "none none none new=a\"lease\"\nends none new=flake",
            "none none new=clock new=a\"lease\"\nends",
        ];
        let arms = arms.map(|words| answers(&part, words));
        let bundle = |build, seed| {
            let invariant = "sim::i2::a I2.a";
            format!(r#""bundle":{{"build":"{build}","seed":"{seed}","invariant":"{invariant}"}}"#)
        };
        let own = r#"{"kind":"own","severity":"s1","fix":"end_work keeps the lease"}"#;
        let planted = r#"{"kind":"planted","severity":"s2","fix":"a read takes one clock"}"#;
        let report = |build, seed, defect| format!(r#"{},"defect":{defect}"#, bundle(build, seed));
        let cause = |seed, rest| format!(r#"{},"cause":{rest}"#, bundle("b1", seed));
        let listed = |contents: &[String]| {
            let item = |content: &String| {
                let id = &hash(format!("{{{content}}}").as_bytes())[..16];
                format!(r#"{{"item":"{id}",{content}}}"#)
            };
            let items: BTreeSet<String> = contents.iter().map(item).collect();
            items.into_iter().collect::<Vec<_>>().join(",")
        };
        let [one, two] = [1, 2].map(|seed| report("b1", seed, own));
        let flake = report("b3", 9, "null");
        let five = report("b2", 1, own);
        let reports = listed(&[one, two, report("b1", 3, planted), five, flake]);
        let causes = listed(&[
            cause(3, r#""a\"lease\"\nends","fix":"a read takes one clock""#),
            cause(3, r#""clock","fix":"a read takes one clock""#),
            cause(1, r#""clock","fix":"end_work keeps the lease""#),
        ]);
        let read = export(&part, &arms.each_ref().map(Vec::as_slice));
        let read = texts(&read.expect("an export"));
        let reports = format!(r#"{{"v":1,"reports":[{reports}]}}"#);
        let causes = format!(r#"{{"v":1,"causes":[{causes}]}}"#);
        assert_eq!(read, [reports, causes]);
    }

    fn ends<T>(read: impl FnOnce() -> T) -> String {
        let ended = catch_unwind(AssertUnwindSafe(read)).err();
        let message = ended.expect("a panic").downcast::<String>();
        *message.expect("a message")
    }

    #[test]
    fn a_redundant_report_and_each_cause_of_one_event_have_items_of_their_own() {
        let laid = development().with("/labels/defects/0/fix", json!("f".repeat(512)));
        let mut laid = laid.with("/labels/events/1/repeat_ok", json!(false));
        let defects = laid.0["labels"]["defects"].as_array_mut();
        defects.expect("a list").reverse();
        let part = part(&laid);
        let [mut c, d] = ["new=lease new new new new", "new=Lease"].map(|own| answers(&part, own));
        c[1].cause = Some([" ", &"\u{e9}".repeat(2_047), " "].concat());
        let export = export(&part, &[&c, &d]).expect("an export");
        let both = texts(&export);
        assert!(both[1].contains(&json!(c[1].cause).to_string()));
        let fixes = both.map(|text| text.matches(&"f".repeat(512)).count());
        assert_eq!(fixes, [2, 3]);
        let marks = marked(&export, |item, _| item["cause"] != "lease");
        let marks = intake(&export, &marks).expect("the marks");
        let [c, d] = [&c, &d].map(|list| scores(&part, list, 100).expect("scores"));
        let supported = [&c, &d].map(|scores| marks.supported(&scores.rows[0].0));
        assert_eq!(
            (supported, marks.accepted(&c)),
            ([Some(false), Some(true)], 3)
        );
    }

    #[test]
    fn the_intake_takes_one_mark_of_each_family_for_each_item() {
        let part = part(&development());
        let records = answers(&part, "new none none new=lease");
        let beyond = answers(&part, "none new none new=clock");
        let [export, other] =
            [&records, &beyond].map(|records| export(&part, &[records]).expect("an export"));
        let sound = marked(&export, |_, _| true);
        let marks = intake(&export, &sound).expect("a sound file");
        let rows = scores(&part, &beyond, 100).expect("scores").rows;
        let (report, cause) = (rows[1].0, rows[3].0);
        assert!(marks.actionable(&cause));
        let [reports, causes] = texts(&other);
        for (ended, text, list, seed) in [
            (ends(|| marks.actionable(&report)), reports, "reports", "2"),
            (ends(|| marks.supported(&cause)), causes, "causes", "3"),
        ] {
            let other: Value = serde_json::from_str(&text).expect("one object");
            let mut items = other[list].as_array().expect("a list").iter();
            let item = items.find(|item| item["bundle"]["seed"] == seed);
            let id = item.expect("an item")["item"].as_str().expect("an id");
            assert!(ended.contains(id), "{ended}");
        }

        let list = sound["marks"].as_array().expect("a list");
        assert_eq!(list.len(), 6);
        let less = |nth| json!([&list[..nth], &list[nth + 1..]].concat());
        let again = |nth: usize, word| {
            let mut mark = list[nth].clone();
            mark["mark"] = json!(word);
            json!([&list[..], &[mark]].concat())
        };
        let stray = "0123456789abcdef";
        let unknown = json!({"item": stray, "family": "a", "mark": "actionable"});
        let unknown = json!([&list[..], &[unknown]].concat());
        let ids = list.iter().filter_map(|mark| mark["item"].as_str());
        let ids: Vec<_> = ids.collect();
        let (first, last) = (&ids[..1], &ids[5..]);
        for (word, pointer, to, places) in [
            ("version", "/v", json!(2), &["marks"][..]),
            ("marks", "/note", json!(1), &[]),
            ("marks", "/marks/0/note", json!(1), &[]),
            ("unknown", "/marks", unknown, &[stray]),
            ("missing", "/marks", less(0), first),
            ("missing", "/marks", less(5), last),
            ("missing", "/marks", json!([]), &ids),
            ("twice", "/marks", again(0, "actionable"), first),
            ("twice", "/marks", again(1, "not-actionable"), first),
            ("twice", "/marks/1/family", json!("a"), first),
            ("other-kind", "/marks/0/mark", json!("supported"), first),
            ("other-kind", "/marks/1/mark", json!("unsupported"), first),
            ("other-kind", "/marks/4/mark", json!("actionable"), last),
            ("other-kind", "/marks/5/mark", json!("not-actionable"), last),
        ] {
            let mut marks = sound.clone();
            put(&mut marks, pointer, to);
            let text = marks.to_string();
            let note = text.find(r#""note""#).map(|at| format!("1:{}", at + 6));
            let mut places = places.iter().copied().chain(note.as_deref());
            let refusal = intake(&export, &marks).expect_err(word);
            assert_eq!(refusal.word, word, "{pointer}: {refusal:?}");
            let placed = places.any(|place| place == refusal.place);
            assert!(placed, "{pointer}: {refusal:?}");
        }
    }

    #[test]
    fn each_mark_left_out_and_each_word_outside_the_form_is_refused() {
        for part in [part(&development()), fixture()] {
            let records = answers(&part, "new=lease");
            let export = export(&part, &[&records]).expect("an export");
            let sound = marked(&export, |_, _| true);
            for nth in 0..4 {
                let [mut third, mut mark, mut less] = [(); 3].map(|()| sound.clone());
                third["marks"][nth]["family"] = json!("c");
                mark["marks"][nth]["mark"] = json!("c");
                less["marks"].as_array_mut().expect("a list").remove(nth);
                let read = |marks| intake(&export, &marks).expect_err("a refusal").word;
                assert_eq!([third, mark, less].map(read), ["marks", "marks", "missing"]);
            }
        }
    }

    #[test]
    fn a_mark_counts_where_both_families_give_it() {
        let part = part(&development());
        let [a, _] = rule_arms(&part);
        let one = answers(&part, "new=lease none none none none new=flake");
        let two = answers(&part, "none none new=lease");
        let other = answers(&part, "new=clock");
        let quiet = answers(&part, "quiet=lease");
        let export = export(&part, &[&a, &one, &two, &other]).expect("an export");
        for (report, cause) in [("ab", "a"), ("ab", "b"), ("a", "ab"), ("b", "ab")] {
            let marks = marked(&export, |item, family| match item["cause"].as_str() {
                None => report.contains(family),
                Some("lease") => cause.contains(family),
                Some(_) => cause != "ab",
            });
            let marks = intake(&export, &marks).expect("a sound file");
            let row = |records, event: usize| {
                let scores = scores(&part, records, 100).expect("scores");
                scores.rows[event - 1].0
            };
            let read = |records, event| {
                let row = row(records, event);
                (marks.actionable(&row), marks.supported(&row))
            };
            let (actionable, supported) = (report == "ab", cause == "ab");
            assert_eq!(read(&a, 1), (actionable, None));
            assert_eq!(read(&one, 1), (actionable, Some(supported)));
            assert_eq!(read(&two, 3), (actionable, Some(supported)));
            assert_eq!(read(&other, 1), (actionable, Some(!supported)));
            assert_eq!(read(&one, 6), (actionable, Some(false)));
            for (records, event) in [(&a, 3), (&quiet, 1)] {
                let row = row(records, event);
                ends(|| marks.actionable(&row));
                ends(|| marks.supported(&row));
            }
        }
    }

    const RULED: &str = r#"{"v":1,"ruling":"a made question","critical":["s1"],"deadline_ms":100,"budget_billionths":1000,"rule":"B","minutes":{"useful":10,"supported":6,"unsupported":15,"redundant":3,"false":10,"missed":60},"bar":{"ratio_per_mille":800,"on_miss":"rule-wins"}}"#;

    fn ruled(pointer: &str, to: Value) -> String {
        let mut value = serde_json::from_str(RULED).expect("one object");
        put(&mut value, pointer, to);
        value.to_string()
    }

    fn inputs(text: &str) -> Result<Inputs, Refusal> {
        Inputs::read(&frozen(&dev(), text), text.as_bytes())
    }

    #[test]
    fn an_inputs_file_under_which_silence_could_cost_less_is_refused() {
        let bare = Inputs::read(&dev(), RULED.as_bytes());
        assert_eq!(bare.map_err(|no| no.word), Err("frozen"));
        let left_out = RULED.replace(r#""ruling":"a made question","#, "");
        assert_eq!(inputs(&left_out).map_err(|no| no.word), Err("inputs"));
        let torn = |own: &str| Inputs::read(&frozen(&dev(), own), b"{").map_err(|no| no.word);
        assert_eq!([torn(RULED), torn("{")], [Err("frozen"), Err("inputs")]);
        for (word, pointer, to) in [
            ("missed", "/minutes/missed", json!(30)),
            ("missed", "/minutes/missed", json!(35)),
            ("sound", "/minutes/missed", json!(36)),
            ("supported", "/minutes/supported", json!(11)),
            ("sound", "/minutes/supported", json!(10)),
            ("useful", "/minutes/useful", json!(16)),
            ("sound", "/minutes/useful", json!(15)),
            ("critical", "/critical", json!(["s2", "s3"])),
            ("sound", "/critical", json!(["s2", "s1"])),
            ("ratio", "/bar/ratio_per_mille", json!(0)),
            ("sound", "/bar/ratio_per_mille", json!(1)),
            ("sound", "/bar/ratio_per_mille", json!(1_000)),
            ("ratio", "/bar/ratio_per_mille", json!(1_001)),
            ("ruling", "/ruling", json!("")),
            ("sound", "/ruling", json!("q".repeat(512))),
            ("ruling", "/ruling", json!("q".repeat(513))),
            ("version", "/v", json!(2)),
            ("inputs", "/note", json!(1)),
        ] {
            let read = inputs(&ruled(pointer, to));
            let read = read.map_or_else(|refusal| refusal.word, |_| "sound");
            assert_eq!(read, word, "{pointer}");
        }
    }

    #[test]
    fn a_refused_inputs_file_is_named_and_its_budget_is_not_told() {
        for (word, pointer, to) in [
            ("missed", "/minutes/redundant", json!(9_363)),
            ("inputs", "/minutes/note", json!(1)),
            ("inputs", "/bar/note", json!(1)),
            ("ratio", "/bar/ratio_per_mille", json!(0)),
        ] {
            let refusal = inputs(&ruled(pointer, to)).expect_err(word);
            assert_eq!(refusal.word, word, "{pointer}");
            assert!(!refusal.place.contains("1000"), "{refusal:?}");
        }
    }

    #[test]
    fn review_minutes_are_a_fixed_sum_by_unit() {
        let mut laid = development();
        for seed in ["11", "12", "13", "14", "15", "16", "17"] {
            laid.push(110, ["b1", seed, "I6.c, I6.d"], Some("d4"), None);
        }
        let part = part(&laid);
        let made = inputs(&ruled("/minutes/false", json!(11))).expect("a sound file");
        let eight = "none ".repeat(8) + &["new=no"; 8].join(" ");
        for (words, expected) in [
            (
                "quiet new none new new quiet none none new",
                [0, 20, 10, 10],
            ),
            ("new=yes none none new=no new=one", [0, 21, 15, 60]),
            ("new=yes new new none none new=yes new", [11, 72, 60, 60]),
            ("new+101=yes new+101 new+81 new+101=yes", [0, 120, 60, 60]),
            (&*eight, [0, 120, 60, 36]),
            (&["quiet"; 16].join(" "), [0, 120, 60, 60]),
        ] {
            let records = answers(&part, words);
            let export = export(&part, &[&records]).expect("an export");
            let own = |item: &Value, family: &str| match item["cause"].as_str() {
                Some(cause) => cause == "yes" || cause == "one" && family == "a",
                None => true,
            };
            let marks = intake(&export, &marked(&export, own)).expect("the marks");
            let scores = scores(&part, &records, made.deadline_ms).expect("scores");
            let units = review_minutes(&scores, Some(&marks), &made.minutes);
            let expected = iter::zip(["flake", "f1", "f2", "f3"], expected);
            assert_eq!(units, expected.collect(), "{words}");
        }
    }

    fn repeated(count: usize, one: i32, rest: &[i32]) -> Vec<i32> {
        [&vec![one; count][..], rest].concat()
    }

    #[test]
    fn the_paired_counts_equal_the_pinned_rows() {
        let paired = |row: &[i32]| Paired::new(row).expect("the counts");
        for (row, counts, ends) in [
            (repeated(6, 4, &[]), [1, 64], json!([4, 4])),
            (repeated(8, 4, &[-5, 0]), [20, 1_006], json!([1, 4])),
            (repeated(7, -4, &[0]), [256, 2], json!([-4, -2])),
            (repeated(9, 4, &[-50]), [513, 512], json!([-14, 4])),
            (repeated(5, 4, &[]), [1, 32], json!(["none", "none"])),
            (
                repeated(1, -100, &[1, 2, -1, -3, 2, -2, -1]),
                [220, 54],
                json!([-49, 1]),
            ),
            (repeated(6, 0, &[1; 6]), [64, 4_096], json!([1, 0])),
        ] {
            let own = paired(&row);
            assert_eq!([own.low, own.high], counts, "{row:?}");
            assert_eq!(json!([own.lo, own.hi]), ends, "{row:?}");
            let of = |set: u64| (0..).zip(&row).filter(move |(nth, _)| set >> nth & 1 == 1);
            let is_level = |set: &u64| of(*set).map(|(_, one)| one).sum::<i32>() == 0;
            let level = (0..1 << own.n).filter(is_level).count() as u64;
            assert_eq!(own.low + own.high, (1 << own.n) + level, "{row:?}");
            let negated = paired(&row.iter().map(|one| -one).collect::<Vec<_>>());
            assert_eq!([negated.high, negated.low], counts, "{row:?}");
            let scaled = paired(&row.iter().map(|one| 1_000 * one).collect::<Vec<_>>());
            assert_eq!([scaled.low, scaled.high], counts, "{row:?}");
            let further = paired(&repeated(1, 0, &row));
            assert_eq!([further.low, further.high], counts.map(|one| 2 * one));
            let sides = |own: Paired| [own.low, own.high].map(|count| is_rare(count, own.n));
            assert_eq!((further.k, sides(further)), (own.k, sides(own)), "{row:?}");
        }
        let wide = [1, 6].map(|count| {
            let own = paired(&repeated(count, i32::MIN, &[i32::MAX]));
            json!([own.low, own.high, own.lo, own.hi])
        });
        let ends = [json!([3, 2, "none", "none"]), json!([127, 2, i32::MIN, -1])];
        assert_eq!(wide, ends);
        let rare = [(25, 10), (26, 10), (u64::MAX, 128)].map(|(count, n)| is_rare(count, n));
        assert_eq!(rare, [true, false, true]);
        let forty = paired(&[1; 40]);
        assert_eq!((forty.low, forty.high), (1, 1 << 40));
        assert_eq!(Paired::new(&[1; 41]).map_err(|no| no.word), Err("units"));
    }

    #[test]
    fn a_side_and_the_ratio_clause_are_exact_products() {
        assert_eq!([6, 7].map(|count| is_rare(count, 8)), [true, false]);
        assert!(!ratio_holds(800, [5_000_000, 4_000_000]));
    }

    const OPEN: &str = "not conclusive";
    const MORE: [i32; 7] = [50, 50, 50, 50, 50, 50, -50];

    /// `words` defaults to arm D with a passing ratio; `c` selects arm C and `over` marks a failing ratio.
    fn read_as(words: &str, differences: &[i32]) -> Reading {
        let holds = |word| words.split(' ').any(|own| own == word);
        let on_miss = [OnMiss::RuleWins, OnMiss::NotConclusive];
        pass_reading(&Facts {
            is_d: !holds("c"),
            capped: holds("cap"),
            critical_miss: holds("miss"),
            lower_recall: holds("recall"),
            on_miss: on_miss[usize::from(holds("open"))],
            paired: Paired::new(differences).expect("the counts"),
            ratio_holds: !holds("over"),
        })
    }

    #[test]
    fn a_pass_reads_by_the_first_rule_that_matches() {
        let [ahead, behind] = [4, -4].map(|one| repeated(6, one, &[0]));
        let [five, apart] = [repeated(5, 4, &[0]), repeated(3, 4, &[-4; 3])];
        let falsifier = repeated(6, 4, &MORE);
        for (words, differences, reading, reason) in [
            ("cap", &ahead, OPEN, "cap"),
            ("cap miss recall", &behind, OPEN, "cap"),
            ("miss", &falsifier, "B wins", "critical-miss"),
            ("miss recall", &five, "B wins", "critical-miss"),
            ("miss open", &falsifier, OPEN, "critical-miss"),
            ("recall", &ahead, "B wins", "recall"),
            ("recall", &five, "B wins", "recall"),
            ("recall open", &ahead, OPEN, "recall"),
            ("", &five, OPEN, "few-units"),
            ("c over open", &behind, "B wins", "interval"),
            ("", &falsifier, "D wins", "bar"),
            ("", &ahead, "D wins", "bar"),
            ("c", &ahead, OPEN, "not-run"),
            ("over", &ahead, OPEN, "bar-missed"),
            ("c over", &ahead, OPEN, "bar-missed"),
            ("over", &apart, OPEN, "no-side"),
            ("", &apart, OPEN, "no-side"),
        ] {
            assert_eq!(read_as(words, differences), (reading, reason), "{words}");
        }
        let holds = [(800, 800, 1_000), (799, 800, 1_000), (1_000, 0, 0)];
        let holds = holds.map(|(ratio, agent, rule)| ratio_holds(ratio, [agent, rule]));
        assert_eq!(holds, [true, false, false]);

        let null = ruled("/ruling", json!(null));
        let other = ruled("/rule", json!("A"));
        for (text, passes, word) in [
            (&*null.replace("\"B\"", "\"A\""), FOUR, "no-ruling"),
            (&*null, [None; 4], "no-ruling"),
            (&*other, [FOUR[0], None, None, FOUR[3]], "rule"),
            (&*other, [None; 4], "rule"),
            (RULED, [None; 4], "no-arm"),
        ] {
            let lines = tabled(&dev(), text, passes, true).0;
            assert_eq!([lines.public, lines.private], kept_back(word, passes));
            let made = inputs(text).expect("a sound file");
            assert_eq!(gate(&dev(), Some(&made), Rule::B, true), Some("dev-part"));
        }
        let (dev, part) = (&dev(), &frozen(&dev(), RULED));
        let less = ruled("/budget_billionths", json!(999));
        for (dev, text, word) in [(dev, &*less, "frozen"), (part, RULED, "part")] {
            let run = Run::new(dev, part, text.as_bytes(), [const { None }; 4]);
            assert_eq!(run.err().map(|no| no.word), Some(word));
        }
    }

    #[test]
    fn a_pass_of_c_reads_by_the_first_four_rules_too() {
        let reasons = ["c cap", "c miss", "c recall"].map(|words| read_as(words, &[4; 6]).1);
        assert_eq!(reasons, ["cap", "critical-miss", "recall"]);
        assert_eq!(read_as("c", &[4; 5]).1, "few-units");
    }

    #[test]
    fn the_run_reads_a_win_only_where_both_passes_read_it() {
        for reason in "cap critical-miss recall few-units bar-missed no-side not-run".split(' ') {
            assert_eq!(run_reading([Some((OPEN, reason)); 2]), (OPEN, reason));
        }
        let first = read_as("", &[&repeated(6, 4, &MORE)[..12], &[0]].concat());
        let second = read_as("miss", &repeated(6, 4, &MORE));
        for (one, two, expected) in [
            (first, first, ("D wins", "both")),
            (("B wins", "interval"), second, ("B wins", "both")),
            (first, second, (OPEN, "passes-differ")),
            (first, (OPEN, "no-side"), (OPEN, "passes-differ")),
            ((OPEN, "cap"), second, (OPEN, "passes-differ")),
            ((OPEN, "cap"), (OPEN, "no-side"), (OPEN, "passes-differ")),
        ] {
            assert_eq!(run_reading([Some(one), Some(two)]), expected);
            assert_eq!(run_reading([Some(two), Some(one)]), expected);
            assert_eq!(run_reading([Some(one), None]), (OPEN, "not-run"));
            assert_eq!(run_reading([None, Some(two)]), (OPEN, "not-run"));
        }
        let passes = [None, Some((D1, 0, false)), None, None];
        let (of_c, _) = tabled(&dev(), RULED, passes, true);
        assert_eq!(of_c.private.matches("not-run").count(), 3);
        let places = r#""passes":["not-run",["not conclusive","not-run"]],"run":["not conclusive","not-run"]"#;
        let pair = r#"{"arm":"C","pass":2,"rule":"B","n":"#;
        let counts = [places, pair, r#""figures":"not-run""#, "\n"];
        let counts = counts.map(|text| of_c.public.matches(text).count());
        assert_eq!(counts, [1, 1, 3, 9], "{}", of_c.public);
    }

    fn dev() -> Part {
        part(&development().with("/manifest/events/3/build", json!("b4")))
    }

    fn twelve() -> Files {
        let mut laid = comparison_part::holdout();
        for (id, family, build, seed) in [
            ("d5", "f7", "b6", "1"),
            ("d6", "f8", "b6", "2"),
            ("d7", "f7", "b8", "1"),
        ] {
            let mut own = laid.0["labels"]["defects"][0].clone();
            (own["id"], own["family"]) = (json!(id), json!(family));
            let defects = laid.0["labels"]["defects"].as_array_mut();
            defects.expect("a list").push(own);
            laid.push(1_110, [build, seed, "I2.a"], Some(id), None);
        }
        let laid = laid.with("/manifest/events/3/at_ms", json!(1_049));
        let laid = laid.with("/manifest/events/3/build", json!("b4"));
        let laid = laid.with("/labels/defects/1/severity", json!("s1"));
        let laid = laid.with("/labels/defects/3/severity", json!("s2"));
        laid.with("/manifest/shift_ms", json!(1_050)).files()
    }

    fn sealing(inputs: &str) -> Vec<u8> {
        let mut freeze = freeze(&twelve());
        freeze["inputs"] = json!(hash(inputs.as_bytes()));
        freeze.to_string().into_bytes()
    }

    fn frozen(dev: &Part, inputs: &str) -> Part {
        read(&twelve(), Some((dev, &sealing(inputs)))).expect("a sound part")
    }

    type Made<'a> = Option<(&'a str, u64, bool)>;

    const D1: &str = "new+1=lease quiet repeat=hold-0001 new+1=lease new+1=lease quiet none repeat=hold-0001 new+1=lease new+1=lease new+1=lease new+1=lease";
    const C1: &str = "new+5=lease new repeat=hold-0001 quiet quiet new=noise none none quiet";
    const FOUR: [Made<'_>; 4] = [
        Some((C1, 1_000, false)),
        Some(("new none new new+101 none none none new", 1_001, false)),
        Some((D1, 1_000, false)),
        Some(("new=lease new none quiet new new none none new", 11, true)),
    ];

    fn told(part: &Part, words: &str, cost: u64) -> Vec<u8> {
        let answers = answers(part, words);
        let rows = iter::zip(&part.manifest.events, &answers).filter_map(|(event, own)| {
            let mut verdicts = ["new", "repeat", "quiet"].into_iter();
            let verdict = verdicts.find(|verdict| json!(own.decision) == *verdict)?;
            let at_ms = event.at_ms + own.elapsed_ms;
            Some((&*own.event, verdict, own.cause.as_deref(), at_ms, cost))
        });
        sealed(document(part, &rows.collect::<Vec<_>>()))
    }

    fn tabled(dev: &Part, text: &str, made: [Made<'_>; 4], favors: bool) -> (Lines, Vec<u8>) {
        let part = &frozen(dev, text);
        let passes = made.map(|made| {
            let (words, spend, capped) = made?;
            let mut root = root(part);
            (root.cost_billionths, root.capped) = (spend, capped);
            let records = records(part, &told(part, words, spend), &root);
            let records = records.expect("a sound document");
            Some(Pass { records, root })
        });
        let run = Run::new(dev, part, text.as_bytes(), passes).expect("a sound file");
        let export = run.export().expect("an export");
        let marks = marked(&export, |item, _| match item["cause"].as_str() {
            Some(cause) => favors && cause == "lease",
            None => favors && item["bundle"]["build"] != "b8",
        });
        let marks = marks.to_string().into_bytes();
        (run.lines(Some(&marks)).expect("the lines"), marks)
    }

    const KEYS: &str = "defects found late missed accepted critical_misses useful redundant false supported unsupported minutes times p95_ms right_ahead right_behind wrong_ahead wrong_behind none";
    const WORDS: &str = "two passes of the agent arm, on planted defects of one simulation, through a host wrapper, under the release prompt, which names neither added member, with labels and marks by model seats and review minutes as a stand-in for a person's time; the reading admits a later ticket alone";

    fn row(place: &str, keys: &str, values: &str) -> String {
        let figures = iter::zip(keys.split(' '), values.split(' '));
        let figures = figures.map(|(key, value)| format!(r#""{key}":{value}"#));
        let figures = figures.collect::<Vec<_>>().join(",");
        format!(r#"{{"arm":{place},"figures":{{{figures}}}}}"#)
    }

    fn kept_back(word: &str, passes: [Made<'_>; 4]) -> [String; 2] {
        let ruled = tabled(&dev(), RULED, FOUR, true).0.public;
        let ahead: String = ruled.split_inclusive('\n').take(3).collect();
        let costs = "spend_billionths budget_billionths over accepted quotient_billionths";
        let kept = r#""kept-back" "#;
        let rows = |keys, values: &str| {
            let places = iter::zip([("C", 1), ("C", 2), ("D", 1), ("D", 2)], passes);
            let rows = places.map(|((arm, nth), pass)| {
                let place = format!(r#""{arm}","pass":{nth}"#);
                let not_run = format!(r#"{{"arm":{place},"figures":"not-run"}}"#);
                pass.map_or(not_run, |_| row(&place, keys, values)) + "\n"
            });
            rows.collect::<String>()
        };
        let public = ahead + &rows(KEYS, &kept.repeat(19)) + &format!("none {word}\n");
        let private = rows(costs, &format!("{kept}1000 {}", kept.repeat(3)));
        [public, private]
    }

    #[test]
    fn the_table_prints_each_column_for_each_arm_and_pass() {
        let (lines, marks) = tabled(&dev(), RULED, FOUR, true);
        let own = hash(&twelve()["manifest.json"]);
        let [rubric, ruled_hash, marks_hash] = [b"rubric", RULED.as_bytes(), &marks].map(hash);
        let expected = [
            format!(r#"{{"part":"holdout","digest":"{own}","events":12,"defects":7,"families":5,"units":6}}"#),
            row(r#""A","pass":null"#, KEYS, "7 7 0 0 6 0 8 0 1 0 0 83 7 0 1 1 0 0 0"),
            row(r#""B","pass":null"#, KEYS, "7 6 0 1 5 1 6 0 1 0 0 130 6 0 2 1 0 1 0"),
            row(r#""C","pass":1"#, KEYS, "7 1 0 6 1 5 2 0 1 1 1 379 1 5 1 0 1 2 4"),
            row(r#""C","pass":2"#, KEYS, "7 1 1 5 1 5 2 2 0 0 0 376 2 101 0 0 0 0 7"),
            row(r#""D","pass":1"#, KEYS, "7 7 0 0 6 0 7 0 0 7 0 42 7 1 2 2 0 0 0"),
            row(r#""D","pass":2"#, KEYS, "7 3 0 4 3 4 4 0 1 1 0 279 3 0 0 0 1 0 5"),
            r#"{"arm":"D","pass":1,"rule":"B","n":6,"k":6,"sum":88,"low":1,"high":64,"lo":4,"hi":54,"ratio_holds":true}"#.to_owned(),
            r#"{"arm":"D","pass":2,"rule":"B","n":6,"k":3,"sum":-149,"low":56,"high":16,"lo":-100,"hi":1,"ratio_holds":false}"#.to_owned(),
            format!(r#"{{"rule":"B","passes":[["D wins","bar"],["{OPEN}","cap"]],"run":["{OPEN}","passes-differ"],"part":"{own}","rubric":"{rubric}","inputs":"{ruled_hash}","marks":"{marks_hash}","words":"{WORDS}"}}"#),
        ];
        assert_eq!(lines.public.lines().collect::<Vec<_>>(), expected);
        assert_eq!(tabled(&dev(), RULED, FOUR, true), (lines, marks));

        let less = "new quiet quiet new new quiet none quiet quiet new quiet new";
        let open = ruled("/bar/on_miss", json!("not-conclusive"));
        let recall = r#"{"rule":"B","passes":[["not conclusive","recall"],"not-run"]"#;
        let by_a = r#""rule":"A","n":6,"k":6,"sum":41,"low":1,"high":64,"lo":4,"hi":11,"ratio_holds":true"#;
        let read_by_a = r#"{"rule":"A","passes":[["D wins","bar"],"not-run"]"#;
        let [below, at] = [323, 324].map(|ratio| ruled("/bar/ratio_per_mille", json!(ratio)));
        let missed = r#""passes":[["not conclusive","bar-missed"]"#;
        let won = r#""passes":[["D wins","bar"]"#;
        for (dev, text, words, expected) in [
            (dev(), below, D1, [missed, r#""ratio_holds":false"#]),
            (dev(), at, D1, [won, r#""ratio_holds":true"#]),
            (dev(), open, less, [recall, r#""rule":"B","n":6"#]),
            (
                part(&development()),
                ruled("/rule", json!("A")),
                D1,
                [by_a, read_by_a],
            ),
        ] {
            let passes = [None, None, Some((words, 0, false)), None];
            let public = tabled(&dev, &text, passes, true).0.public;
            let holds = expected.iter().all(|text| public.contains(text));
            assert!(holds, "{public}");
        }
    }

    const SWAPPED: &str = "new+50=lease quiet new new=no new+101 quiet none quiet none new new new";
    const LATER: &str = "new=lease quiet new new=no new quiet none quiet new+102 new quiet new";

    #[test]
    fn each_value_of_the_inputs_file_reaches_the_lines() {
        let mut own = serde_json::from_str(RULED).expect("one object");
        let minutes = json!({"useful": 20, "supported": 1, "unsupported": 30, "redundant": 5, "false": 7, "missed": 100});
        put(&mut own, "/critical", json!(["s2", "s1"]));
        put(&mut own, "/deadline_ms", json!(101));
        put(&mut own, "/budget_billionths", json!(1_001));
        put(&mut own, "/minutes", minutes);
        put(&mut own, "/bar/ratio_per_mille", json!(952));
        let pass = Some((SWAPPED, 1_001, false));
        let lines = tabled(&dev(), &own.to_string(), [None, None, pass, pass], true).0;
        let text = lines.public + &lines.private;
        let figures = "7 6 0 1 5 1 6 1 0 1 1 216 6 101 1 2 0 0 1";
        let reading = r#"["B wins","critical-miss"]"#;
        for held in [
            &*row(r#""D","pass":2"#, KEYS, figures),
            r#""ratio_holds":true"#,
            &format!(r#""passes":[{reading},{reading}],"run":["B wins","both"]"#),
            r#""budget_billionths":1001,"accepted":5,"quotient_billionths":201}}"#,
        ] {
            assert!(text.contains(held), "{held}: {text}");
        }
    }

    #[test]
    fn a_pass_of_d_is_read_by_its_own_defects_and_beside_no_pass_of_c() {
        let of_d = |text: &str, passes, favors| tabled(&dev(), text, passes, favors).0.public;
        let [swapped, later] = [SWAPPED, LATER].map(|words| Some((words, 0, false)));
        let text = ruled("/deadline_ms", json!(101));
        let public = of_d(&text, [None, None, swapped, later], true);
        let places = r#""passes":[["not conclusive","few-units"],["B wins","recall"]]"#;
        assert!(public.contains(places), "{public}");

        let public = of_d(RULED, [later, None, None, swapped], false);
        let pair = r#""pass":2,"rule":"B","n":6,"k":5,"sum":-53,"#;
        let counts = [r#""low":"#, pair, r#""accepted":0"#];
        let counts = counts.map(|text| public.matches(text).count());
        assert_eq!(counts, [1, 1, 4], "{public}");
    }

    #[test]
    fn the_public_output_holds_no_cost() {
        let keys = "spend_billionths budget_billionths accepted quotient_billionths";
        let over = "spend_billionths budget_billionths over accepted quotient_billionths";
        let [marked, unmarked] = [true, false].map(|favors| tabled(&dev(), RULED, FOUR, favors).0);
        let expected = [
            row(r#""C","pass":1"#, keys, "1000 1000 1 1000"),
            row(r#""C","pass":2"#, over, "1001 1000 true 1 1001"),
            row(r#""D","pass":1"#, keys, "1000 1000 6 167"),
            row(r#""D","pass":2"#, keys, "11 1000 3 4"),
        ];
        assert_eq!(marked.private.lines().collect::<Vec<_>>(), expected);
        let undefined = row(r#""D","pass":2"#, keys, r#"11 1000 0 "undefined""#);
        assert_eq!(unmarked.private.lines().last(), Some(&*undefined));

        let dearer = FOUR.map(|made| made.map(|(words, spend, capped)| (words, spend + 7, capped)));
        let dearer = tabled(&dev(), RULED, dearer, true).0;
        assert_eq!(dearer.public, marked.public);
        assert_ne!(dearer.private, marked.private);
        let less = ruled("/budget_billionths", json!(999));
        let public = tabled(&dev(), &less, FOUR, true).0.public;
        let [less, more] = [&*less, RULED].map(|text| hash(text.as_bytes()));
        assert_eq!(public.replace(&less, &more), marked.public);
    }

    #[test]
    fn the_nearest_rank_holds_at_five_counts() {
        let ranks = [0, 1, 19, 20, 21, 100].map(|count| nearest_rank((1..=count).rev().collect()));
        assert_eq!(json!(ranks), json!(["none", 1, 19, 19, 20, 95]));
    }

    const NAMES: [&str; 9] = [
        "HOLDOUT", "FREEZE", "RULED", "MARKS", "EXPORT", "C1", "C2", "D1", "D2",
    ];

    fn said<E: Debug>(name: &str) -> impl Fn(E) -> String {
        move |fault| format!("TOD_COMPARISON_{name}: {fault:?}")
    }

    fn regular(path: &Path) -> io::Result<Vec<u8>> {
        let is_file = fs::metadata(path)?.is_file();
        let other = || io::Error::other("no regular file");
        is_file.then(|| fs::read(path)).ok_or_else(other)?
    }

    fn named<E: Debug>(name: &str) -> impl Fn(E) -> String {
        move |fault| format!("{name}: {fault:?}")
    }

    type Saved<T> = Result<(Vec<u8>, Root, T), String>;

    fn saved<T>(name: &str, folder: &Path, look: impl FnOnce(&dyn RecordStore) -> T) -> Saved<T> {
        let document = regular(&folder.join("reports.json")).map_err(named(name))?;
        let data = folder.join("data");
        let _lease = lock(&data).map_err(named(name))?;
        let mains = every_main_file(&data).map_err(named(name))?;
        let host = HostFns::system();
        host.drop_logs(&mains).map_err(named(name))?;
        let torn = host.read_pairs(&mains).map(|(_, word)| word);
        torn.map_or(Ok(()), Err).map_err(named(name))?;
        let stores = open_as_found(&data).map_err(named(name))?;
        let root = Root::read(&stores.records).map_err(named(name))?;
        Ok((document, root, look(&stores.records)))
    }

    fn entry(held: &dyn Fn(&str) -> Option<OsString>, dev: &Part) -> Result<String, String> {
        if NAMES.iter().all(|name| held(name).is_none()) {
            let rule = stronger(dev).map_err(|no| no.place)?;
            let word = gate(dev, None, rule, false).expect("a word of the gate");
            return Ok(format!("{}none {word}\n", part_line(dev)));
        }
        let path = |name| PathBuf::from(held(name).unwrap_or_default());
        let (marked, not_run) = (held("MARKS").is_some(), Path::new("not-run"));
        let mut taken = BTreeSet::new();
        for name in NAMES.into_iter().filter(|name| marked || *name != "MARKS") {
            let own = path(name);
            let left_out = NAMES[5..].contains(&name) && own == not_run;
            let real = own.canonicalize().ok().filter(|_| own.is_absolute());
            if !(left_out || real.is_some_and(|real| taken.insert(real))) {
                return Err(said(name)("no absolute path of its own that stands"));
            }
        }
        let freeze = regular(&path("FREEZE")).map_err(said("FREEZE"))?;
        let laid = files(&path("HOLDOUT")).map_err(said("HOLDOUT"))?;
        let part = read(&laid, Some((dev, &freeze)));
        let part = &part.map_err(said("HOLDOUT by TOD_COMPARISON_FREEZE"))?;
        let ruled = regular(&path("RULED")).map_err(said("RULED"))?;
        Inputs::read(part, &ruled).map_err(said("RULED"))?;
        let marks = marked.then(|| regular(&path("MARKS"))).transpose();
        let marks = marks.map_err(said("MARKS"))?;
        let (mut passes, mut arrivals) = ([const { None }; 4], BTreeSet::new());
        for (own, name) in iter::zip(&mut passes, &NAMES[5..]) {
            let folder = path(name);
            if folder != not_run {
                let variable = format!("TOD_COMPARISON_{name}");
                let (document, root, ()) = saved(&variable, &folder, |_| ())?;
                let mut ids = root.arrivals.keys().cloned();
                if !ids.all(|id| arrivals.insert(id)) {
                    return Err(said(name)("an event row of an earlier pass"));
                }
                let records = records(part, &document, &root).map_err(said(name))?;
                *own = Some(Pass { records, root });
            }
        }
        let run = Run::new(dev, part, &ruled, passes).map_err(said("RULED"))?;
        let lines = run.lines(marks.as_deref());
        let lines = lines.map_err(said("MARKS by TOD_COMPARISON_HOLDOUT"))?;
        let own: Vec<_> = match marked {
            true => vec![("costs.jsonl", lines.private)],
            false => {
                let export = run.export().map_err(said("HOLDOUT"))?;
                let names = ["export-reports.json", "export-causes.json"];
                iter::zip(names, texts(&export)).collect()
            }
        };
        let folder = path("EXPORT").canonicalize().map_err(said("EXPORT"))?;
        let own = own.into_iter();
        let own: Vec<_> = own.map(|(name, text)| (folder.join(name), text)).collect();
        let is_taken = |name: &PathBuf| taken.contains(name) || name.is_dir();
        if own.iter().any(|(name, _)| is_taken(name)) {
            return Err(said("EXPORT")("the name of its file is taken"));
        }
        let staged = |name: &Path| name.with_extension(format!("{}.new", process::id()));
        for (name, text) in &own {
            let file = fs::File::create_new(staged(name));
            let file = file.and_then(|mut file| file.write_all(text.as_bytes()));
            file.map_err(said("EXPORT"))?;
        }
        for (name, _) in &own {
            fs::rename(staged(name), name).map_err(said("EXPORT"))?;
        }
        Ok(lines.public)
    }

    fn arrived(part: &Part, event: &Event) -> kept::Event {
        let at = kept::Timestamp::from_millis(event.at_ms);
        let scope = ScopeId::mint(at, 1).expect("an id");
        let (own, sent) = (CompartmentId::of(scope), enveloped(event));
        let arrival = delivery(part, &event.case)["event"].take();
        let id = arrival.as_str().expect("a text").parse().expect("an id");
        let source = ["triage", "intake"][usize::from(event.malformed.is_some())];
        let source = kept::SourceId::new(source).expect("a name");
        let key = kept::DeliveryKey::new(&event.case).expect("a key");
        let key = kept::DeliveryId::new(source, key);
        let kind = kept::EventKind::new("made").expect("a kind");
        let sent = ContentHash::of(sent.as_bytes());
        kept::Event::new(id, key, kind, sent, scope, own, at)
    }

    fn lay(store: &dyn RecordStore, part: &Part) {
        let event = arrived(part, &part.manifest.events[0]);
        let (at, scope, own) = (event.created_at, event.scope, event.compartment);
        let id = kept::NoteId::mint(at, 5).expect("an id");
        let alert = ContentHash::of(AlertKind::Budget.text().as_bytes());
        let note = kept::Note::new(id, alert, scope, own, at);
        let rows = Transaction::new().put(Stored::Event(event), Expect::Absent);
        let rows = rows.put(Stored::Note(note), Expect::Absent);
        store.commit(rows).expect("the rows stand");
    }

    #[test]
    fn the_entry() {
        let prefix = "TOD_COMPARISON_";
        let names = env::vars_os().filter_map(|(name, _)| name.into_string().ok());
        let names = names.filter_map(|name| name.strip_prefix(prefix).map(str::to_owned));
        let names: Vec<String> = names.collect();
        let known = |name: &String| NAMES.contains(&&**name);
        assert!(names.iter().all(known), "{names:?}");
        let dev = fixture();
        let lines = entry(&|name| env::var_os(format!("{prefix}{name}")), &dev).expect("the lines");
        print!("{lines}");
        let expected = part_line(&dev) + "none dev-part\n";
        assert!(!names.is_empty() || lines == expected, "{lines}");
    }

    #[test]
    fn the_entry_names_the_variable_that_fails() {
        let root = create(Path::new(env!("CARGO_TARGET_TMPDIR")), "comparison-entry");
        let write = |path: &str, text: &[u8]| fs::write(root.join(path), text).expect("a file");
        for holdout in ["HOLDOUT", "other"] {
            for folder in ["cases", "evidence"] {
                fs::create_dir_all(root.join(holdout).join(folder)).expect("a directory");
            }
            for (path, text) in twelve() {
                write(&format!("{holdout}/{path}"), &text);
            }
        }
        for name in &NAMES[4..] {
            fs::create_dir(root.join(name)).expect("a directory");
        }
        write(
            "other/manifest.json",
            &[&*twelve()["manifest.json"], b"\n"].concat(),
        );
        write("FREEZE", &sealing(RULED));
        write("RULED", RULED.as_bytes());
        write("MARKS", b"");
        write("moved", RULED.replace("1000", "1001").as_bytes());
        symlink(root.join("D1"), root.join("link")).expect("a link");
        let at = |name: &str| Some(root.join(name).into_os_string());
        let mut whole = BTreeMap::from(NAMES.map(|name| (name, at(name))));
        let entry = |held: &BTreeMap<_, _>| entry(&|name| Option::clone(&held[name]), &dev());

        let mut faults = vec![
            ("HOLDOUT", at("other"), "frozen"),
            ("FREEZE", at("moved"), "freeze"),
            ("RULED", at("moved"), "frozen"),
            ("D2", at("link"), "of its own"),
            ("C1", at("C1"), "NotFound"),
        ];
        for name in NAMES {
            let values = [Some("".into()), Some("src".into()), at("absent"), None];
            faults.extend(values.map(|value| (name, value, "that stands")));
        }
        let device = |name| (name, Some("/dev/null".into()), "no regular file");
        faults.extend(["FREEZE", "RULED", "MARKS"].map(device));
        faults.retain(|(name, value, _)| (*name, value) != ("MARKS", &None));
        for (name, value, word) in faults {
            let mut held = whole.clone();
            held.insert(name, value);
            let refusal = entry(&held).expect_err(name);
            let named = refusal.contains(&format!("TOD_COMPARISON_{name}"));
            assert!(named && refusal.contains(word), "{name}: {refusal}");
        }

        whole.insert("MARKS", None);
        for name in &NAMES[5..] {
            whole.insert(name, Some("not-run".into()));
        }
        let causes = root.join("EXPORT/export-causes.json");
        let refused = |held: &BTreeMap<_, _>| {
            let refusal = entry(held).expect_err("a taken name");
            let files = fs::read_dir(root.join("EXPORT")).expect("a directory");
            assert_eq!(files.count(), 1, "{refusal}");
            assert!(refusal.starts_with("TOD_COMPARISON_EXPORT: "), "{refusal}");
        };
        fs::create_dir(&causes).expect("a directory");
        refused(&whole);
        fs::remove_dir(&causes).expect("the directory is removed");
        fs::write(&causes, RULED).expect("a file");
        let mut held = whole.clone();
        held.insert("RULED", at("EXPORT/export-causes.json"));
        refused(&held);
        let ahead = entry(&whole).expect("the lines ahead of the run");
        assert_eq!(ahead.matches(r#""accepted":"none""#).count(), 2, "{ahead}");
        assert!(ahead.ends_with("}\nnone no-arm\n"), "{ahead}");
        let written = |name| fs::read(root.join("EXPORT").join(name)).expect("a file");
        let counts = || {
            ["export-reports.json", "export-causes.json"].map(|name| {
                let items: Value = serde_json::from_slice(&written(name)).expect("one object");
                ["reports", "causes"].map(|list| items[list].as_array().map(Vec::len))
            })
        };
        assert_eq!(counts(), [[Some(9), None], [None, Some(0)]]);

        let part = frozen(&dev(), RULED);
        let made = |name: &str, words: &str| {
            write(&format!("{name}/reports.json"), &told(&part, words, 3));
            create_stores(&root.join(name).join("data")).expect("both stores are made")
        };
        drop(made("D2", "none"));
        drop(made("C1", "none"));
        lay(&made("D1", "new+5=lease").records, &part);
        let copy = [root.join("D1/."), root.join("C2")];
        let copy = Command::new("/bin/cp").arg("-a").args(copy).status();
        assert!(copy.expect("cp runs").success());
        let torn = open_as_found(&root.join("C1/data")).expect("both stores open");
        lay(&torn.records, &part);
        let log = root.join("C1/data/records/store.db-wal");
        fs::copy(&log, root.join("log")).expect("a log");
        drop(torn);
        fs::rename(root.join("log"), &log).expect("a log");
        let main = log.with_extension("db");
        let bytes = fs::read(&main).expect("a main file");
        fs::write(&main, &bytes[..4_096]).expect("a cut");

        whole.extend([("D1", at("D1")), ("D2", at("D2"))]);
        let lease = lock(&root.join("D1/data")).expect("a lease");
        let refusal = entry(&whole).expect_err("a held root");
        assert_eq!(refusal, "TOD_COMPARISON_D1: Held");
        drop(lease);
        for (name, named, word) in [("C1", "C1", "cover"), ("C2", "D1", "an event row")] {
            let mut held = whole.clone();
            held.insert(name, at(name));
            let refusal = entry(&held).expect_err(name);
            let is_named = refusal.starts_with(&format!("TOD_COMPARISON_{named}: "));
            assert!(is_named && refusal.contains(word), "{refusal}");
        }
        let ran = entry(&whole).expect("the lines ahead of the marks");
        assert_eq!(ran + "none no-arm\n", ahead);
        assert_eq!(counts(), [[Some(9), None], [None, Some(1)]]);
        let passes = [
            None,
            None,
            Some(("new+5=lease", 0, true)),
            Some(("none", 0, false)),
        ];
        let (lines, marks) = tabled(&dev(), RULED, passes, true);
        whole.insert("MARKS", at("MARKS"));
        let refusal = entry(&whole).expect_err("an empty marks file");
        assert!(refusal.starts_with("TOD_COMPARISON_MARKS"), "{refusal}");
        write("MARKS", &marks);
        let places = r#""passes":[["not conclusive","cap"],["B wins","critical-miss"]],"run":["not conclusive","passes-differ"]"#;
        assert!(lines.public.contains(places), "{}", lines.public);
        symlink(root.join("moved"), root.join("EXPORT/costs.jsonl")).expect("a link");
        assert_eq!(entry(&whole), Ok(lines.public));
        let moved = fs::read_to_string(root.join("moved")).expect("a file");
        assert!(moved.contains("1001"), "{moved}");
        assert_eq!(written("costs.jsonl"), lines.private.into_bytes());
        write("EXPORT/costs.jsonl", &marks);
        whole.insert("MARKS", at("EXPORT/costs.jsonl"));
        let refusal = entry(&whole).expect_err("marks at the output's name");
        assert!(refusal.starts_with("TOD_COMPARISON_EXPORT"), "{refusal}");
        fs::remove_dir_all(root).expect("the directory is removed");
    }

    const PASS: [&str; 3] = ["TOD_PASS", "TOD_PASS_PART", "TOD_PASS_FREEZE"];

    fn completed(part: &Part, store: &dyn RecordStore) -> Result<bool, String> {
        let scan = |kind| store.scan(kind).map_err(named(PASS[0]));
        let (tasks, rows) = (scan(RecordKind::Task)?, scan(RecordKind::Event)?);
        let ended = tasks.iter().all(|row| {
            matches!(row.record(), Stored::Task(task) if [Done, Cancelled].contains(&task.state))
        });
        let events = part.manifest.events.iter();
        let sound = events.filter(|event| event.malformed.is_none());
        let sent = |event: &Event| ContentHash::of(enveloped(event).as_bytes());
        let owed = sound.map(|event| ("triage", &*event.case, sent(event)));
        let mut owed: BTreeSet<_> = owed.collect();
        let is_of = |id, row: &Stored| matches!(row, Stored::Task(task) if task.id == id);
        let stands = |id| tasks.iter().any(|row| is_of(id, row.record()));
        for row in &rows {
            if let Stored::Event(event) = row.record()
                && event.task.is_some_and(stands)
            {
                let (source, key) = (event.delivery_id.source(), event.delivery_id.key());
                owed.remove(&(source.as_str(), key.as_str(), event.payload_hash));
            }
        }
        Ok(ended && owed.is_empty())
    }

    fn printed(part: &Part, document: &[u8], root: &Root, whole: bool) -> Result<String, Refusal> {
        let text = lines(&records(part, document, root)?);
        let rows = text.lines().map(|line| format!("\ntod-record {line}"));
        let ids = root.arrivals.keys().map(|id| format!("{id}\n"));
        let arrivals = hash(ids.collect::<String>().as_bytes());
        let (digest, events) = (&part.digest, part.manifest.events.len());
        let (capped, cost) = (root.capped, root.cost_billionths);
        let pass = format!(
            r#"tod-pass {{"part":"{digest}","events":{events},"completed":{whole},"capped":{capped},"cost_billionths":{cost},"arrivals":"{arrivals}"}}"#
        );
        Ok(pass + &rows.collect::<String>())
    }

    fn pass_text(all: Vec<(OsString, OsString)>, dev: &Part) -> Result<Option<String>, String> {
        let own = all.into_iter();
        let own = own.map(|(name, value)| (name.to_string_lossy().into_owned(), value));
        let held: BTreeMap<_, _> = own.filter(|(name, _)| name.starts_with(PASS[0])).collect();
        if held.is_empty() {
            return Ok(None);
        }
        let [pass, laid, freeze] = PASS;
        for name in held.keys().map(|name| &**name).chain([pass, laid]) {
            let own = held.get(name).map_or(Path::new(""), Path::new);
            if !(PASS.contains(&name) && own.is_absolute() && own.exists()) {
                return Err(named(name)("not one of three absolute paths that stand"));
            }
        }
        let beside = held.get(freeze).map(|own| regular(own.as_ref()));
        let beside = beside.transpose().map_err(named(freeze))?;
        let files = files(held[laid].as_ref()).map_err(named(laid))?;
        let part = read(&files, beside.as_deref().map(|bytes| (dev, bytes)));
        let by = [laid, "TOD_PASS_PART by TOD_PASS_FREEZE"][usize::from(beside.is_some())];
        let part = &part.map_err(named(by))?;
        let folder = held[pass].as_ref();
        let (document, root, whole) = saved(pass, folder, |store| completed(part, store))?;
        let text = printed(part, &document, &root, whole?);
        text.map(Some).map_err(named(pass))
    }

    fn lay_pass(store: &dyn RecordStore, part: &Part, absent: &str, loose: &str, state: TaskState) {
        let first = arrived(part, &part.manifest.events[0]);
        let (at, scope, own) = (first.created_at, first.scope, first.compartment);
        let id = |draw| kept::TaskId::mint(at, draw).expect("an id");
        let tasks = [(2, Done), (3, state), (4, Done)].map(|(draw, state)| {
            let task = kept::Task::new(id(draw), kept::Serves::Goal, scope, own, at);
            Stored::Task(kept::Task { state, ..task })
        });
        let events = part.manifest.events.iter();
        let events = events.filter(|event| event.case != absent);
        let events = events.map(|event| {
            let mut row = arrived(part, event);
            row.task = (event.case != loose && event.malformed.is_none()).then(|| id(2));
            Stored::Event(row)
        });
        let put = |rows: Transaction, row| rows.put(row, Expect::Absent);
        let rows = events.chain(tasks).fold(Transaction::new(), put);
        store.commit(rows).expect("the rows stand");
    }

    #[test]
    fn the_records_of_a_pass() {
        let dev = fixture();
        if let Some(text) = pass_text(env::vars_os().collect(), &dev).expect("the records") {
            return println!("{text}");
        }
        let document = told(&dev, "new+5=a\nb repeat+7=dev-0001 quiet", 3);
        let mut root = root(&dev);
        root.cost_billionths = 11;
        let text = printed(&dev, &document, &root, true).expect("the records");
        println!("{text}");
        let mut expected = r#"tod-pass {"part":"29b21e0f2501ac367e009a8d6272757275904387e191af473a5f5438b9fdb6c9","events":44,"completed":true,"capped":false,"cost_billionths":11,"arrivals":"4007269c2fde31f54dcb565860b164b480f149da79cbeb7f34a9601ffe35173c"}
tod-record {"event":"dev-0001","decision":"new","with":null,"cause":"a\nb","elapsed_ms":5,"cost_billionths":3}
tod-record {"event":"dev-0002","decision":"repeat","with":"dev-0001","cause":null,"elapsed_ms":7,"cost_billionths":3}
tod-record {"event":"dev-0003","decision":"quiet","with":null,"cause":null,"elapsed_ms":0,"cost_billionths":3}"#.to_owned();
        for Event { case, .. } in &dev.manifest.events[3..] {
            let word = ["none", "refused"][usize::from(case == "dev-0041")];
            expected += &format!(
                "\ntod-record {{\"event\":\"{case}\",\"decision\":\"{word}\",\"with\":null,\"cause\":null,\"elapsed_ms\":0,\"cost_billionths\":0}}"
            );
        }
        assert_eq!(text, expected);
        root.capped = true;
        let capped = text.replace(r#""capped":false"#, r#""capped":true"#);
        assert_eq!(printed(&dev, &document, &root, true), Ok(capped));
        for (absent, loose, state, whole) in [
            ("", "", Done, true),
            ("dev-0041", "", Cancelled, true),
            ("dev-0044", "", Done, false),
            ("dev-0041", "dev-0044", Done, false),
            ("dev-0041", "", TaskState::Pending, false),
            ("dev-0041", "", TaskState::Running, false),
            ("dev-0041", "", TaskState::Waiting, false),
        ] {
            let store = InMemoryRecordStore::new();
            lay_pass(&store, &dev, absent, loose, state);
            assert_eq!(
                completed(&dev, &store),
                Ok(whole),
                "{absent} {loose} {state:?}"
            );
        }
        let [first, last] = [0, 43].map(|index| arrived(&dev, &dev.manifest.events[index]));
        for (absent, source, task, whole) in [
            ("dev-0044", "triage", 2, true),
            ("dev-0044", "triage", 9, false),
            ("", "other", 2, false),
        ] {
            let store = InMemoryRecordStore::new();
            lay_pass(&store, &dev, absent, "dev-0044", Done);
            let mut row = last.clone();
            row.id = kept::EventId::mint(first.created_at, 6).expect("an id");
            let source = kept::SourceId::new(source).expect("a name");
            row.delivery_id = kept::DeliveryId::new(source, row.delivery_id.key().clone());
            row.task = kept::TaskId::mint(first.created_at, task);
            let row = Transaction::new().put(Stored::Event(row), Expect::Absent);
            store.commit(row).expect("the row stands");
            assert_eq!(completed(&dev, &store), Ok(whole), "{absent} {task}");
        }
        let store = InMemoryRecordStore::new();
        lay_pass(&store, &self::dev(), "", "", Done);
        let read = [self::dev(), part(&development())].map(|part| completed(&part, &store));
        assert_eq!(read, [Ok(true), Ok(false)], "one event has another build");
    }

    #[test]
    fn a_saved_pass_is_read_by_its_three_variables() {
        let scratch = create(Path::new(env!("CARGO_TARGET_TMPDIR")), "comparison-pass");
        let write = |path: &str, text: &[u8]| fs::write(scratch.join(path), text).expect("a file");
        for folder in "part/cases part/evidence dev/cases dev/evidence pass open bare".split(' ') {
            fs::create_dir_all(scratch.join(folder)).expect("a directory");
        }
        let laid = Laid::sound("holdout", 2_000_000_000_000, ["f21", "f22", "f23"]).files();
        let (dev, freeze) = (fixture(), freeze(&laid).to_string().into_bytes());
        let part = read(&laid, Some((&dev, &freeze))).expect("a sound part");
        for (name, files) in [("part", laid), ("dev", development().files())] {
            for (path, text) in files {
                write(&format!("{name}/{path}"), &text);
            }
        }
        write("freeze", &freeze);
        let [told, none] = ["new+5=lease", "none"].map(|words| told(&part, words, 3));
        let made = [("pass", &told), ("open", &told), ("bare", &none)];
        let [pass, open, bare] = made.map(|(name, document)| {
            write(&format!("{name}/reports.json"), document);
            create_stores(&scratch.join(name).join("data")).expect("both stores are made")
        });
        lay_pass(&pass.records, &part, "", "", Done);
        lay_pass(&open.records, &part, "", "", TaskState::Running);
        let copy = [scratch.join("pass"), scratch.join("copy")];
        let copy = Command::new("/bin/cp").arg("-a").args(copy).status();
        assert!(copy.expect("cp runs").success());
        drop([pass, open, bare]);
        let stores = scratch.join("copy/data/records");
        let files = ["store.db", "store.db-wal"].map(|name| fs::read(stores.join(name)));
        let rows = files.map(|own| own.expect("a file").windows(5).any(|text| text == b"hold-"));
        assert_eq!(rows, [false, true], "the log alone holds the rows");

        let at = format!("{}/", scratch.display());
        let read = |values: &str| {
            let names = "TOD_PASS TOD_PASS_PART TOD_PASS_FREEZE TOD_PASSES".split(' ');
            let own = iter::zip(names, values.split(' ')).filter(|(_, value)| *value != "-");
            let own = own.map(|(name, value)| (name.into(), value.replace('@', &at).into()));
            pass_text(own.collect(), &dev).map(|text| text.expect("a variable"))
        };
        let main = fs::File::open(stores.join("store.db")).expect("a main file");
        let refusal = read("@copy @part @freeze").expect_err("a main file that is open");
        assert!(refusal.starts_with("TOD_PASS: Held("), "{refusal}");
        drop(main);
        let data = scratch.join("pass/data");
        let own = saved(PASS[0], &scratch.join("pass"), |_| lock(&data).err());
        let held = Some(tod::stores::Unlocked::Held);
        assert_eq!(own.map(|(.., refused)| refused), Ok(held));
        let pass = printed(&part, &told, &root(&part), true).expect("the records");
        let open = pass.replace(r#""completed":true"#, r#""completed":false"#);
        let bare = printed(&part, &none, &Root::default(), false).expect("the records");
        let read_as = |name| read(&format!("@{name} @part @freeze")).expect("the records");
        let texts = ["pass", "pass", "copy", "copy", "open", "bare"].map(read_as);
        assert_eq!(texts, [&*pass, &pass, &pass, &pass, &open, &bare]);
        let [own, other] = [&pass, &bare].map(|text| text.split('"').nth(15));
        assert_ne!(own, other, "the 16th piece is the value of arrivals");
        let values = ["pass", "part", "freeze"].map(|name| scratch.join(name));
        let mut own = Command::new(env::current_exe().expect("the test binary"));
        let name = "comparison::the_records_of_a_pass";
        own.args(["--exact", name, "--show-output"]);
        own.env_clear().envs(iter::zip(PASS, values));
        let own = own.output().expect("the test binary runs");
        let shown = String::from_utf8(own.stdout).expect("a text");
        let whole = format!("\n---- {name} stdout ----\n{pass}\n\n\nsuccesses:\n");
        assert!(own.status.success() && shown.contains(&whole), "{shown}");
        write("copy/reports.json", b"{");
        let by = "TOD_PASS_PART by TOD_PASS_FREEZE";
        for (values, name, word) in [
            ("@pass - -", "TOD_PASS_PART", "stand"),
            ("- @part -", "TOD_PASS", "stand"),
            ("- - @freeze", "TOD_PASS", "stand"),
            (" - -", "TOD_PASS", "stand"),
            (" @part -", "TOD_PASS", "stand"),
            ("@pass @part ", "TOD_PASS_FREEZE", "stand"),
            ("@pass @part src", "TOD_PASS_FREEZE", "stand"),
            ("@pass @part @absent", "TOD_PASS_FREEZE", "stand"),
            ("@pass src -", "TOD_PASS_PART", "stand"),
            ("@absent @part -", "TOD_PASS", "stand"),
            ("- - - @pass", "TOD_PASSES", "stand"),
            ("@pass @part @freeze @pass", "TOD_PASSES", "stand"),
            ("@pass @part @pass", "TOD_PASS_FREEZE", "no regular file"),
            ("@pass @freeze @freeze", "TOD_PASS_PART", "NotADirectory"),
            ("@pass @part -", "TOD_PASS_PART", "alone"),
            ("@pass @part @pass/reports.json", by, "freeze"),
            ("@pass @dev @freeze", by, "frozen"),
            ("@pass @dev -", "TOD_PASS", "unknown"),
            ("@part @part @freeze", "TOD_PASS", "NotFound"),
            ("@copy @part @freeze", "TOD_PASS", "document"),
        ] {
            let refusal = read(values).expect_err(values);
            let is_named = refusal.starts_with(&format!("{name}: "));
            assert!(is_named && refusal.contains(word), "{values}: {refusal}");
        }
        fs::remove_dir_all(scratch).expect("the directory is removed");
    }
}
