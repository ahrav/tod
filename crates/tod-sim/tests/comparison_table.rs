#[path = "support/comparison_part.rs"]
#[allow(dead_code, reason = "the scores read a part of the set's support")]
mod comparison_part;

mod comparison {
    use std::collections::BTreeSet;
    use std::panic::{AssertUnwindSafe, catch_unwind};
    use std::path::Path;

    use serde_json::{Value, json};
    use tod_sim::comparison::arm::{Decision, Record, exact, grouped};
    use tod_sim::comparison::labels::Defect;
    use tod_sim::comparison::labels::Severity::{S1, S2};
    use tod_sim::comparison::marks::{Export, Marks, export};
    use tod_sim::comparison::scores::{Scores, scores};
    use tod_sim::comparison::set::{Event, Part, Refusal, files, read};

    use crate::comparison_part::{Laid, development, hash, put};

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
}
