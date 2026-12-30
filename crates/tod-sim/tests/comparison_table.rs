#[path = "support/comparison_part.rs"]
#[allow(dead_code, reason = "the scores read a part of the set's support")]
mod comparison_part;

mod comparison {
    use std::collections::BTreeSet;
    use std::slice;

    use serde_json::{Value, json};
    use tod_sim::comparison::arm::{Decision, Record, exact, grouped};
    use tod_sim::comparison::labels::Defect;
    use tod_sim::comparison::labels::Severity::{S1, S2};
    use tod_sim::comparison::marks::{Export, Marks, export};
    use tod_sim::comparison::scores::scores;
    use tod_sim::comparison::set::{Event, Part, Refusal, read};

    use crate::comparison_part::{Laid, development, hash, put};

    fn part(laid: &Laid) -> Part {
        read(&laid.files(), None).expect("a sound part")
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
        let reported = kinds(
            &part,
            &answers(&part, "quiet new new quiet new new refused"),
        );
        assert_eq!(reported, "wrong useful redundant wrong useful false - - -");
        let quiet = kinds(&part, &answers(&part, "quiet quiet repeat new quiet"));
        assert_eq!(quiet, "wrong wrong wrong useful wrong - - - -");
        let [a, b] = rule_arms(&part).map(|records| kinds(&part, &records));
        assert_eq!(a, "useful useful right useful useful false - right useful");
        assert_eq!(b, "useful right right wrong useful false - right useful");

        let mut records = answers(&part, "new");
        records.swap(0, 1);
        for records in [&records[..], &records[2..]] {
            let refusal = scores(&part, records, 0).expect_err("another list");
            assert_eq!(refusal.word, "records");
        }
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
        let times = part.manifest.events.iter().map(|event| event.at_ms);
        assert!(times.eq([0, 60, 70, 80, 90, 100, 110, 120, 140]));
        for (words, expected) in [
            ("quiet new+40", "Found100 Missed Missed Missed"),
            ("quiet new+41", "Late101 Missed Missed Missed"),
            ("none none none quiet", "Missed Missed Missed Missed"),
            ("new+61 repeat", "Found61 Missed Missed Missed"),
            ("new+90 new+10", "Found70 Missed Missed Missed"),
            ("new+10 new", "Found10 Missed Missed Missed"),
            ("new+150 new", "Found60 Missed Missed Missed"),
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

    fn marked(export: &Export<'_>, favors: impl Fn(&Value, &str) -> bool) -> Value {
        let items: Value = serde_json::from_str(&export.text()).expect("one object");
        let mut marks = Vec::new();
        for (list, words) in [
            ("reports", ["not-actionable", "actionable"]),
            ("causes", ["unsupported", "supported"]),
        ] {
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

    #[test]
    fn a_critical_miss_and_an_accepted_defect_read_their_lists() {
        let laid = development().with("/labels/defects/1/severity", json!("s2"));
        let part = part(&laid.with("/labels/defects/3/severity", json!("s3")));
        let ids = |defects: Vec<&Defect>| defects.iter().map(|one| &*one.id).collect::<String>();
        let rule = answers(&part, "none none none new new");
        let rule = scores(&part, &rule, 100).expect("scores");
        for (words, [s1, both, new]) in [
            ("new none none none new", ["", "d2", ""]),
            ("new", ["d3", "d2d3", "d3"]),
            ("none", ["d1d3", "d1d2d3", "d3"]),
            ("new none none new new+101", ["d3", "d3", "d3"]),
        ] {
            let records = answers(&part, words);
            let arm = scores(&part, &records, 100).expect("scores");
            assert_eq!(ids(arm.critical_misses(&[S1])), s1, "{words}");
            assert_eq!(ids(arm.critical_misses(&[S1, S2])), both, "{words}");
            assert_eq!(ids(arm.new_critical_misses(&[S1], &rule)), new, "{words}");
        }

        let records = answers(&part, "quiet new new");
        let export = export(&part, &[&records]).expect("an export");
        for (first, later, accepted) in [("ab", "", 1), ("", "ab", 0), ("a", "ab", 0)] {
            let marks = marked(&export, |item, family| {
                let is_first = item["bundle"]["seed"] == "2";
                (if is_first { first } else { later }).contains(family)
            });
            let marks = intake(&export, &marks).expect("the marks");
            for (deadline_ms, accepted) in [(10, accepted), (9, 0)] {
                let scores = scores(&part, &records, deadline_ms).expect("scores");
                assert_eq!(marks.accepted(&scores), accepted, "{first} {later}");
            }
        }
    }

    #[test]
    fn the_export_has_equal_bytes_for_every_order_of_the_arms_and_passes() {
        let part = part(&development());
        let [a, b] = rule_arms(&part);
        let one = "new=lease quiet none new=lease new none none none new=clock";
        let two = "quiet new none new=lease none none none none new=clock";
        let passes = [a, b, answers(&part, one), answers(&part, two)];
        let read = |order: [usize; 4]| {
            let arms = order.map(|nth| &*passes[nth]);
            export(&part, &arms).expect("an export").text()
        };
        let text = read([0, 1, 2, 3]);
        let orders = (0..256).map(|nth| [nth / 64, nth / 16 % 4, nth / 4 % 4, nth % 4]);
        let orders = orders.filter(|order| BTreeSet::from(*order).len() == 4);
        assert_eq!(orders.clone().count(), 24);
        for order in orders {
            assert_eq!(read(order), text, "{order:?}");
        }

        let items: Value = serde_json::from_str(&text).expect("one object");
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
        let part = part(&development());
        let arms = [
            "new new",
            "none new none new",
            "none none none new=a\"lease\"\nends",
            "none none none new=a\"lease\"\nends none new=flake",
            "none none new=clock new=a\"lease\"\nends",
        ];
        let arms = arms.map(|words| answers(&part, words));
        let fix = r#""fix":"end_work keeps the lease""#;
        let bundle = |build, seed| {
            let invariant = "sim::i2::a I2.a";
            format!(r#""bundle":{{"build":"{build}","seed":"{seed}","invariant":"{invariant}"}}"#)
        };
        let known = |seed| {
            let defect = format!(r#"{{"kind":"own","severity":"s1",{fix}}}"#);
            format!(r#"{},"defect":{defect}"#, bundle("b1", seed))
        };
        let flake = bundle("b3", 9) + r#","defect":null"#;
        let suspected = |seed, cause| format!(r#"{},"cause":"{cause}",{fix}"#, bundle("b1", seed));
        let listed = |contents: &[String]| {
            let item = |content: &String| {
                let id = &hash(format!("{{{content}}}").as_bytes())[..16];
                format!(r#"{{"item":"{id}",{content}}}"#)
            };
            let items: BTreeSet<String> = contents.iter().map(item).collect();
            items.into_iter().collect::<Vec<_>>().join(",")
        };
        let reports = listed(&[known(1), known(2), known(3), flake]);
        let causes = listed(&[suspected(3, r#"a\"lease\"\nends"#), suspected(1, "clock")]);
        let read = export(&part, &arms.each_ref().map(Vec::as_slice));
        let text = read.expect("an export").text();
        let expected = format!(r#"{{"v":1,"reports":[{reports}],"causes":[{causes}]}}"#);
        assert_eq!(text, expected);
        for word in ["dev-", "arm", "pass", "event", "case", "_ms"] {
            assert!(!text.contains(word), "{word}");
        }
    }

    #[test]
    fn the_intake_takes_one_mark_of_each_family_for_each_item() {
        let part = part(&development());
        let records = answers(&part, "new none none new=lease");
        let export = export(&part, &[&records]).expect("an export");
        let sound = marked(&export, |_, _| true);
        intake(&export, &sound).expect("a sound file");
        let list = sound["marks"].as_array().expect("a list");
        assert_eq!(list.len(), 6);
        let less = |nth| json!([&list[..nth], &list[nth + 1..]].concat());
        let again = |nth: usize, word| {
            let mut mark = list[nth].clone();
            mark["mark"] = json!(word);
            json!([list, slice::from_ref(&mark)].concat())
        };
        for (word, pointer, to) in [
            ("version", "/v", json!(2)),
            ("marks", "/note", json!(1)),
            ("marks", "/marks/0/note", json!(1)),
            ("marks", "/marks/0/family", json!("c")),
            ("marks", "/marks/0/mark", json!("helpful")),
            ("unknown", "/marks/0/item", json!("0123456789abcdef")),
            ("missing", "/marks", less(0)),
            ("missing", "/marks", less(1)),
            ("missing", "/marks", less(5)),
            ("missing", "/marks", json!([])),
            ("twice", "/marks", again(0, "actionable")),
            ("twice", "/marks", again(1, "not-actionable")),
            ("twice", "/marks", again(5, "unsupported")),
            ("twice", "/marks/1/family", json!("a")),
            ("other-kind", "/marks/0/mark", json!("supported")),
            ("other-kind", "/marks/1/mark", json!("unsupported")),
            ("other-kind", "/marks/4/mark", json!("actionable")),
            ("other-kind", "/marks/5/mark", json!("not-actionable")),
        ] {
            let mut marks = sound.clone();
            put(&mut marks, pointer, to);
            let refusal = intake(&export, &marks).expect_err(word);
            assert_eq!(refusal.word, word, "{pointer}: {refusal:?}");
        }
    }

    #[test]
    fn a_mark_counts_where_both_families_give_it() {
        let part = part(&development());
        let [a, _] = rule_arms(&part);
        let one = answers(&part, "new=lease none none none none new=flake");
        let two = answers(&part, "none none new=lease");
        let export = export(&part, &[&a, &one, &two]).expect("an export");
        for (families, given) in [("ab", true), ("a", false), ("b", false), ("", false)] {
            let marks = marked(&export, |item, family| {
                item["bundle"]["seed"] != "1" || families.contains(family)
            });
            let marks = intake(&export, &marks).expect("a sound file");
            let read = |records, event: usize| {
                let scores = scores(&part, records, 100).expect("scores");
                let row = scores.rows[event - 1].0;
                (marks.actionable(&row), marks.supported(&row))
            };
            assert_eq!(read(&a, 1), (given, false));
            assert_eq!(read(&one, 1), (given, given));
            assert_eq!(read(&two, 3), (given, given));
            assert_eq!(read(&one, 6), (true, false));
        }
    }
}
