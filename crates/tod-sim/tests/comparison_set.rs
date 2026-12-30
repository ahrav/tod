#![cfg(unix)]

#[path = "support/bundle_directory.rs"]
mod bundle_directory;
#[path = "support/comparison_part.rs"]
mod comparison_part;

mod comparison {
    use std::collections::BTreeSet;
    use std::io::{self, Write};
    use std::os::unix::fs::symlink;
    use std::path::{Path, PathBuf};
    use std::{env, fs};

    use serde_json::{Value, json};
    use tod_sim::comparison::set::{self, Event, Files, Part, Refusal, complete, read};
    use tod_sim::eval::case::{self, CaseSet, hex};
    use tod_sim::eval::replay::{Memory, read_directory};
    use tod_sim::eval::version::DoNothing;

    use crate::bundle_directory::create;
    use crate::comparison_part::*;

    const TEXT: &str = "evidence/dev-0001.txt";
    const CASE: &str = "cases/dev-0001.json";

    #[track_caller]
    fn refused(read: Result<Part, Refusal>, word: &str) -> String {
        let refusal = read.expect_err(word);
        assert_eq!(refusal.word, word, "{refusal:?}");
        refusal.place
    }

    fn beside(holdout: &Files, development: &Part, freeze: &Value) -> Result<Part, Refusal> {
        read(holdout, Some((development, freeze.to_string().as_bytes())))
    }

    fn edited(files: &Files, path: &str, pointer: &str, to: Value) -> Files {
        let mut value = serde_json::from_slice(&files[path]).expect("one object");
        put(&mut value, pointer, to);
        let mut files = files.clone();
        files.insert(path.to_owned(), value.to_string().into_bytes());
        files
    }

    fn relisted(files: Files) -> Files {
        let manifest: Value = serde_json::from_slice(&files[MANIFEST]).expect("one object");
        let mut listed = manifest["files"].clone();
        for entry in listed.as_array_mut().expect("a list") {
            let path = entry["path"].as_str().expect("a path");
            entry["hash"] = json!(hash(&files[path]));
        }
        edited(&files, MANIFEST, "/files", listed)
    }

    fn respelled(files: &Files, path: &str, from: &str, to: &str) -> Files {
        let text = String::from_utf8(files[path].clone()).expect("a text");
        assert_eq!(text.matches(from).count(), 1, "{path} holds {from:?} once");
        let mut files = files.clone();
        files.insert(path.to_owned(), text.replacen(from, to, 1).into_bytes());
        files
    }

    #[test]
    fn one_edit_of_a_sound_part_is_refused_with_its_fault_s_word() {
        let sound = development().files();
        let [e1, e7, e9, d4] = ["dev-0001", "dev-0007", "dev-0009", "d4"];
        for (word, at, path, pointer, to) in [
            ("manifest", "", MANIFEST, "/note", json!(1)),
            ("manifest", "", MANIFEST, "/events/0/note", json!(1)),
            ("manifest", "", MANIFEST, "/quiet/0/note", json!(1)),
            ("manifest", "", MANIFEST, "/files/0/note", json!(1)),
            ("version", MANIFEST, MANIFEST, "/v", json!(2)),
            ("form", "shift_ms", MANIFEST, "/shift_ms", json!(45)),
            ("form", e1, MANIFEST, "/events/0/case", json!("dev-0002")),
            ("form", e9, MANIFEST, "/events/8/case", json!("dev-0010")),
            ("form", e1, MANIFEST, "/events/0/seed", json!("01")),
            ("form", e1, MANIFEST, "/events/0/seed", json!("+1")),
            ("form", e1, MANIFEST, "/events/0/build", json!("")),
            ("form", e1, MANIFEST, "/events/0/malformed", json!(true)),
            ("form", e7, MANIFEST, "/events/6/malformed", json!(false)),
            ("order", MANIFEST, MANIFEST, "/events/1/at_ms", json!(9)),
            ("cases", MANIFEST, MANIFEST, "/cases", json!(hash(b""))),
            ("labels", "", LABELS, "/note", json!(1)),
            ("labels", "", LABELS, "/defects/0/note", json!(1)),
            ("labels", "", LABELS, "/events/0/note", json!(1)),
            ("labels", "", LABELS, "/agreement/note", json!(1)),
            ("labels", "", LABELS, "/agreement/first/note", json!(1)),
            ("version", LABELS, LABELS, "/v", json!(2)),
            ("form", "4", LABELS, "/defects/3/id", json!("4")),
            ("form", d4, LABELS, "/defects/3/family", json!("fx")),
            ("form", d4, LABELS, "/defects/3/family", json!("f03")),
            ("form", d4, LABELS, "/defects/3/fix", json!("")),
            ("form", d4, LABELS, "/defects/3/fix", json!("x".repeat(513))),
        ] {
            let files = relisted(edited(&sound, path, pointer, to));
            let place = refused(read(&files, None), word);
            assert!(at.is_empty() || place == at, "{word} at {place}");
        }
        for (word, path, from, to) in [
            ("labels", LABELS, "\"made\":\"flake\",", ""),
            ("case", CASE, "\"v\":1}", "\"v\":1} "),
            ("case", CASE, "\"distinct\"", "\"duplicate\""),
            ("evidence", TEXT, "case sim::i2::a", "case sim::i2::b"),
            ("evidence", TEXT, "seed 1", "seed 10"),
            ("evidence", TEXT, "failure: I2.a:", "failure: I2.a, I2.b:"),
        ] {
            let files = relisted(respelled(&sound, path, from, to));
            let place = refused(read(&files, None), word);
            assert!(word == "labels" || place == e1, "{word} at {place}");
        }
        for failure in ["I6.c: 1 row", "I6.c\nwords"] {
            let laid = development().with("/manifest/events/8/failure", json!(failure));
            assert_eq!(refused(read(&laid.files(), None), "evidence"), e9);
        }
        let sized = |length| {
            let mut files = sound.clone();
            files.get_mut(TEXT).expect("a text").resize(length, b'x');
            relisted(files)
        };
        read(&sized(65_536), None).expect("a text at the bound");
        assert_eq!(refused(read(&sized(65_537), None), "evidence"), e1);
        let mut gone = sized(0);
        assert_eq!(refused(read(&gone, None), "evidence"), e1);
        gone.remove(TEXT);
        let text = respelled(&sound, TEXT, "1 row", "2 row");
        let labels = respelled(&sound, LABELS, "\"left\":0", "\"left\":1");
        let mut absent = sound.clone();
        absent.remove(CASE);
        for (files, path) in [(text, TEXT), (labels, LABELS), (absent, CASE), (gone, TEXT)] {
            assert_eq!(refused(read(&files, None), "moved"), path);
        }

        let mut files = sound.clone();
        let other = files["evidence/dev-0002.txt"].clone();
        let one = files.insert(TEXT.to_owned(), other).expect("a text");
        files.insert("evidence/dev-0002.txt".to_owned(), one);
        assert_eq!(refused(read(&relisted(files), None), "evidence"), e1);
        for fix in ["x".to_owned(), "x".repeat(512)] {
            let files = relisted(edited(&sound, LABELS, "/defects/3/fix", json!(fix)));
            read(&files, None).expect("a fix at its bound");
        }

        let manifest: Value = serde_json::from_slice(&sound[MANIFEST]).expect("one object");
        let listed = manifest["files"].as_array().expect("a list");
        assert!(listed.is_sorted_by_key(|entry| entry["path"].as_str()));
        let left_out = listed[..listed.len() - 1].to_vec();
        let twice = [&listed[..1], &listed[..1], &listed[2..]].concat();
        let repeated = [&listed[..1], listed].concat();
        let turned = [&listed[1..2], &listed[..1], &listed[2..]].concat();
        let malformed = [json!({"path": "evidence/dev-0007.txt", "hash": hash(b"")})];
        let extra = [&listed[..15], &malformed, &listed[15..]].concat();
        let behind = [&listed[..], &malformed].concat();
        for listed in [left_out, twice, repeated, turned, extra, behind] {
            let files = edited(&sound, MANIFEST, "/files", json!(listed));
            assert_eq!(refused(read(&files, None), "files"), MANIFEST);
        }

        let ahead = read(&sound, None).expect("a sound part");
        let held = |(id, text): (&String, &Vec<u8>)| sound[&format!("evidence/{id}.txt")] == *text;
        assert!(ahead.evidence.len() == 8 && ahead.evidence.iter().all(held));
        let sound = holdout().files();
        let unshifted = edited(&sound, MANIFEST, "/shift_ms", json!(null));
        assert_eq!(refused(read(&unshifted, None), "form"), "shift_ms");
        for (word, at, pointer, to) in [
            ("freeze", "", "/note", json!(1)),
            ("version", "freeze", "/v", json!(2)),
            ("form", "freeze", "/rubric", json!("A".repeat(64))),
            ("form", "freeze", "/rubric", json!("a".repeat(65))),
            ("form", "freeze", "/inputs", json!("a".repeat(63))),
            ("form", "freeze", "/inputs", json!("g".repeat(64))),
            ("frozen", MANIFEST, "/part", json!(hash(b"another part"))),
        ] {
            let mut frozen = freeze(&sound);
            put(&mut frozen, pointer, to);
            let place = refused(beside(&sound, &ahead, &frozen), word);
            assert!(at.is_empty() || place == at, "{word} at {place}");
        }
        for shift in [1_010, 1_100] {
            let files = holdout().with("/manifest/shift_ms", json!(shift)).files();
            beside(&files, &ahead, &freeze(&files)).expect("a shift at an end of the list");
        }
        for (word, at, pointer, to) in [
            ("form", "shift_ms", "/manifest/shift_ms", json!(1_009)),
            ("form", "shift_ms", "/manifest/shift_ms", json!(1_101)),
            ("family", "f3", "/labels/defects/1/family", json!("f3")),
            ("time", MANIFEST, "/manifest/events/0/at_ms", json!(99)),
        ] {
            let files = holdout().with(pointer, to).files();
            assert_eq!(refused(beside(&files, &ahead, &freeze(&files)), word), at);
        }
    }

    #[test]
    fn a_listed_file_s_hash_is_judged_ahead_of_its_parse() {
        let mut files = development().files();
        files.insert(LABELS.to_owned(), b"{".to_vec());
        assert_eq!(refused(read(&files, None), "moved"), LABELS);
        assert_eq!(refused(read(&relisted(files), None), "labels"), "1:1");
    }

    fn write(root: &Path, files: &Files, sync: fn(&fs::File) -> io::Result<()>) -> io::Result<()> {
        for (path, text) in files {
            let path = root.join(path);
            fs::create_dir_all(path.parent().expect("a directory"))?;
            let other = path.with_extension("tmp");
            let mut file = fs::File::create_new(&other)?;
            let synced = file.write_all(text).and_then(|()| sync(&file));
            let laid = synced.and_then(|()| fs::rename(&other, path));
            laid.inspect_err(|_| fs::remove_file(other).expect("the sibling is removed"))?;
        }
        Ok(())
    }

    #[test]
    fn a_file_is_swapped_whole_and_read_within_its_bound() {
        let scratch = create(Path::new(env!("CARGO_TARGET_TMPDIR")), "comparison");
        let [root, second] = ["part", "second"].map(|name| scratch.join(name));
        let part = development().files();
        write(&root, &part, fs::File::sync_all).expect("the files stand");
        fs::hard_link(root.join(MANIFEST), &second).expect("a second name");
        let next = |path: &str| (path.to_owned(), vec![b' '; 65_537]);
        let failed = write(&root, &[next(MANIFEST)].into(), |f| f.set_len(u64::MAX));
        failed.expect_err("a length that no file has");
        assert_eq!(set::files(&root).expect("the directory reads"), part);
        let whole = [MANIFEST, LABELS, "README.md"].map(next).into();
        write(&root, &whole, fs::File::sync_all).expect("the files stand");
        assert_eq!(fs::read(second).expect("a file"), part[MANIFEST]);

        let text = fs::File::create(root.join(TEXT)).expect("a file");
        let failed = |path| {
            let error = set::files(&root).err()?;
            error.to_string().contains(path).then_some(error.kind())
        };
        for length in [65_536, 65_537, 1 << 40] {
            text.set_len(length).expect("a length");
            let over = (length > 65_536).then_some(io::ErrorKind::FileTooLarge);
            assert_eq!(failed(TEXT), over);
        }
        for folder in ["evidence", "cases"] {
            fs::remove_dir_all(root.join(folder)).expect("the directory is removed");
            assert_eq!(failed(folder), Some(io::ErrorKind::NotFound));
        }
        fs::remove_dir_all(scratch).expect("the directory is removed");
    }

    #[test]
    fn a_stray_file_of_a_directory_is_refused() {
        let mut part = development().files();
        part.insert("README.md".to_owned(), b"the part's counts".to_vec());
        read(&part, None).expect("a part with its README");
        for (path, kind, word) in [
            ("cases/x.json", "{}", "stray"),
            ("evidence/.x.log", "", "stray"),
            ("more/", "directory", "stray"),
            ("cases/more/", "directory", "stray"),
            ("evidence/cases/", "directory", "stray"),
            ("README.md/", "directory", "stray"),
            ("evidence/link.txt/", "link", "stray"),
            ("evidence/dev-0003.txt", "link", "moved"),
            ("cases/", "link", "stray"),
            ("evidence/", "link", "stray"),
        ] {
            let scratch = create(Path::new(env!("CARGO_TARGET_TMPDIR")), "comparison");
            let [root, held] = ["part", "held"].map(|name| scratch.join(name));
            write(&root, &part, |_| Ok(())).expect("the files stand");
            assert_eq!(set::files(&root).expect("the directory reads"), part);
            let entry = root.join(path.trim_end_matches('/'));
            let stood = fs::rename(&entry, &held).is_ok();
            match kind {
                "directory" => fs::create_dir(entry).expect("a directory"),
                "link" if stood => symlink(held, entry).expect("a link"),
                "link" => symlink("dev-0001.txt", entry).expect("a link"),
                text => fs::write(entry, text).expect("a file"),
            }
            let files = set::files(&root).expect("the directory reads");
            fs::remove_dir_all(scratch).expect("the directory is removed");
            assert_eq!(refused(read(&files, None), word), path);
        }
    }

    #[test]
    fn each_rule_of_the_labels_closure_has_its_word() {
        let sound = development();
        let labels = &sound.0["labels"];
        let more = |id| {
            let mut defects = labels["defects"].as_array().expect("a list").clone();
            defects.push(defects[0].clone());
            defects[4]["id"] = json!(id);
            json!(defects)
        };
        let events = labels["events"].as_array().expect("a list");
        let mut late = json!(events);
        late[0]["first"] = json!(false);
        late[7]["first"] = json!(true);
        let mut turned = events.clone();
        turned.swap(2, 7);
        let [e1, e2, e6, e7, e8] = ["dev-0001", "dev-0002", "dev-0006", "dev-0007", "dev-0008"];
        for (word, at, pointer, to) in [
            ("events", LABELS, "/events/0/case", json!("dev-0002")),
            ("events", LABELS, "/events", json!(events[..8])),
            ("events", LABELS, "/events", json!(turned)),
            ("null-defect", e2, "/events/1/defect", json!(null)),
            ("null-defect", e8, "/events/7/defect", json!(null)),
            ("null-defect", e6, "/events/5/defect", json!("d1")),
            ("null-defect", e7, "/events/6/defect", json!("d1")),
            ("made-malformed", e6, "/events/5/made", json!("malformed")),
            ("made-malformed", e7, "/events/6/made", json!("flake")),
            ("unknown-defect", e2, "/events/1/defect", json!("d9")),
            ("repeat-ok", e6, "/events/5/repeat_ok", json!(true)),
            ("repeat-ok", e1, "/events/0/repeat_ok", json!(true)),
            ("two-defects", e8, "/events/7/defect", json!("d2")),
            ("made-repeat", e1, "/events/0/made", json!("repeat")),
            ("made-repeat", e2, "/events/1/made", json!("repeat")),
            ("defect-twice", "d1", "/defects", more("d1")),
            ("no-event", "d9", "/defects", more("d9")),
            ("no-first", "d2", "/events/3/first", json!(false)),
            ("two-firsts", "d1", "/events/7/first", json!(true)),
            ("late-first", "d1", "/events", late),
        ] {
            let files = edited(&sound.files(), LABELS, pointer, to);
            assert_eq!(refused(read(&relisted(files), None), word), at);
        }
        let other = development().with("/manifest/events/8/seed", json!("1"));
        read(&other.files(), None).expect("a second failure of one build and seed");
        let other = other.with("/manifest/events/8/failure", json!("I2.a"));
        let other = other.with("/manifest/events/8/sim_case", json!("sim::i1::a"));
        read(&other.files(), None).expect("a failure of a second simulation case");
    }

    #[test]
    fn a_part_less_one_control_is_refused_with_that_control_s_word() {
        let label = |case| {
            json!({"case": case, "defect": "d2", "first": false,
            "repeat_ok": false, "made": null})
        };
        let event = |case, at, seed| {
            json!({"case": case, "at_ms": at, "build": "b1", "seed": seed,
            "sim_case": "sim::i2::a", "failure": "I2.a"})
        };
        let one_build = event("dev-0005", 50, "4");
        for (word, pointer, to) in [
            ("no-seeds", "/manifest/events/1/build", json!("b4")),
            ("no-causes", "/manifest/events/3/failure", json!("I1.a")),
            ("no-causes", "/manifest/events/3/sim_case", json!("sim::b")),
            ("no-regression", "/labels/defects/2/family", json!("f4")),
            ("no-regression", "/manifest/events/4", one_build),
            ("no-flake", "/labels/events/5", label("dev-0006")),
            ("no-flake", "/manifest/events/5/build", json!("b1")),
            ("no-flake", "/manifest/events/5/seed", json!("1")),
            ("no-windows", "/manifest/quiet", json!([window(90, 100)])),
            ("no-windows", "/manifest/quiet", json!([window(30, 40)])),
            ("no-windows", "/manifest/quiet/1/to_ms", json!(101)),
        ] {
            let files = development().with(pointer, to).files();
            assert_eq!(refused(read(&files, None), word), MANIFEST);
        }
        let none = development().with("/manifest/events/6", event("dev-0007", 70, "7"));
        let none = none.with("/labels/events/6", label("dev-0007"));
        assert_eq!(refused(read(&none.files(), None), "no-malformed"), MANIFEST);
        for (word, made) in [("no-flake", "flake"), ("no-malformed", "malformed")] {
            let mut two = development();
            two.push(200, ["b5", "5", "I2.a"], None, Some(made));
            assert_eq!(refused(read(&two.files(), None), word), MANIFEST);
        }
        let mut family = development();
        for seed in 100..105 {
            family.push(200, ["b1", &seed.to_string(), "I2.a"], Some("d1"), None);
        }
        read(&family.files(), None).expect("a family of eight events that are not made");
        family.push(200, ["b1", "105", "I2.a"], Some("d1"), None);
        assert_eq!(refused(read(&family.files(), None), "no-cap"), "f1");
    }

    #[test]
    fn a_window_holds_its_first_millisecond_and_not_its_last() {
        let with_window = |from, to| {
            let laid = development().with("/manifest/quiet/0", window(from, to));
            read(&laid.files(), None).map(|_| ())
        };
        assert_eq!(with_window(41, 50), Ok(()));
        assert_eq!(with_window(30, 40), Ok(()));
        for (from, to) in [(40, 50), (30, 41)] {
            let refusal = with_window(from, to).expect_err("a first event at 40 inside");
            assert_eq!(refusal.word, "no-windows");
        }
    }

    #[test]
    fn a_case_equals_its_hand_written_text() {
        const ONE: &str = r#"{"address":"951149517d67ee5cdabe37fb5d88666d53a6685804eb180cc5ce1f61cfd250ee","text":"{\"v\":1,\"feed\":\"dst\",\"id\":\"dev-0001\",\"body\":{\"build\":\"b1\",\"seed\":1,\"invariant\":\"sim::i2::a I2.a\",\"artifacts\":[]}}"}"#;
        const TWO: &str = r#"{"address":"4825d4f1d53160cb13001e7f23659f33fd9604812db47d573a3f0e7c34de06cc","text":"{\"v\":1,\"feed\":\"dst\",\"id\":\"dev-0002\",\"body\":{\"build\":\"b1\",\"seed\":2,\"invariant\":\"sim::i2::a I2.a\",\"artifacts\":[]}}"}"#;
        const THREE: &str = r#"{"address":"32e6296a526352ac5e42b936a4a3ee95bcd76c52cb6f19748729f4050e9b098b","text":"{\"v\":1,\"feed\":\"dst\",\"id\":\"dev-0003\",\"body\":{\"build\":\"b1\",\"seed\":1,\"invariant\":\"sim::i2::a I2.a\",\"artifacts\":[]}}"}"#;
        const SEVEN: &str = r#"{"address":"68c54bc43f2bb8278005b5a3ccd25920a56625f62c237716df729b389431dc6d","text":"{\"v\":1,\"feed\":\"dst\",\"id\":\"dev-0007\",\"body\":{\"build\":\"b1\",\"seed\":1,\"artifacts\":[]}}"}"#;
        const EIGHT: &str = r#"{"address":"21628049c6e7626d59ef5f1215592503a131ffc5d20a0639d173ab3dabb2438f","text":"{\"v\":1,\"feed\":\"dst\",\"id\":\"dev-0008\",\"body\":{\"build\":\"b1\",\"seed\":1,\"invariant\":\"sim::i2::a I2.a\",\"artifacts\":[]}}"}"#;
        let files = development().files();
        let rows: [(&str, &str, &[&str]); 5] = [
            ("dev-0001", "distinct", &[ONE]),
            ("dev-0002", "duplicate", &[TWO]),
            ("dev-0003", "duplicate", &[THREE, ONE]),
            ("dev-0007", "quiet", &[SEVEN]),
            ("dev-0008", "duplicate", &[EIGHT, ONE, THREE]),
        ];
        for (id, label, inputs) in rows {
            let inputs = inputs.join(",");
            let written = format!(
                r#"{{"did":{{}},"id":"{id}","inputs":[{inputs}],"label":"{label}","project":"tod","split":"dev","v":1}}"#
            );
            let derived = String::from_utf8(files[&format!("cases/{id}.json")].clone());
            assert_eq!(derived.expect("a text"), written);
        }
        let again = holdout().files();
        let hold = String::from_utf8(again["cases/hold-0001.json"].clone()).expect("a text");
        let end = r#""label":"distinct","project":"tod","split":"holdout","v":1}"#;
        assert!(hold.ends_with(end), "{hold}");
        let held = files.iter().filter(|(path, _)| path.starts_with("cases/"));
        let texts = held.map(|(_, text)| String::from_utf8_lossy(text));
        let cases = texts.map(|text| case::read(&text).expect("a case"));
        let set = CaseSet::new(cases.collect()).expect("a set");
        let manifest: Value = serde_json::from_slice(&files[MANIFEST]).expect("one object");
        assert_eq!(manifest["cases"], hex(set.digest().as_bytes()));

        let mut again = files.clone();
        again.insert(CASE.to_owned(), b"a stale text".to_vec());
        complete(&mut again).expect("a complete part completes");
        assert_eq!(again, files);
        let marked = Laid::files(&development().with("/labels/events/5/first", json!(true)));
        read(&marked, None).expect("a flake marked first outside a quiet window");
        let case = String::from_utf8_lossy(&marked["cases/dev-0006.json"]);
        assert!(case.contains(r#""label":"quiet""#), "{case}");
        let mut laid = development();
        for _ in 0..13 {
            laid.push(200, ["b1", "1", "I2.a"], Some("d1"), Some("repeat"));
        }
        read(&laid.files(), None).expect("a case of sixteen inputs");
        laid.push(200, ["b1", "1", "I2.a"], Some("d1"), Some("repeat"));
        let refusal = laid.completed().expect_err("a case of seventeen inputs");
        assert_eq!((refusal.word, &*refusal.place), ("case", "dev-0023"));
        let wide = |build: &str| development().with("/manifest/events/6/build", json!(build));
        for build in ["b".repeat(32_688), "\"".repeat(16_300) + &"b".repeat(58)] {
            read(&wide(&build).files(), None).expect("a case at its bound");
            let refusal = wide(&(build + "b")).completed().expect_err("one byte more");
            assert_eq!((refusal.word, &*refusal.place), ("case", "dev-0007"));
        }
    }

    #[test]
    fn an_envelope_frames_the_values_that_the_event_holds_now() {
        const SECOND: &str = r#"{"v":1,"feed":"dst","id":"dev-0001","body":{"build":"b1","seed":2,"invariant":"sim::i2::a I2.a","artifacts":[]}}"#;
        const MOST: &str = r#"{"v":1,"feed":"dst","id":"a \"b\"","body":{"build":"b1","seed":18446744073709551615,"artifacts":[]}}"#;
        const PARSED: &str = r#"{"case":"a \"b\"","at_ms":1,"build":"b1","seed":"18446744073709551615","malformed":true}"#;
        let part = read(&development().files(), None).expect("a sound part");
        let mut event = part.manifest.events[0].clone();
        event.seed = "2".to_owned();
        assert_eq!(event.envelope().as_deref(), Some(SECOND));
        let mut event: Event = serde_json::from_str(PARSED).expect("an event");
        assert_eq!(event.envelope().as_deref(), Some(MOST));
        event.seed = "02".to_owned();
        assert_eq!(event.envelope(), None);
    }

    #[test]
    fn a_completion_that_is_refused_leaves_the_files_as_they_stood() {
        let mut sound = development().files();
        sound.retain(|path, _| !path.starts_with("cases/"));
        let list = ["v", "part", "events", "quiet", "shift_ms"]
            .map(|key| development().0["manifest"][key].clone());
        let [mut listed, mut unlabeled, mut unproven] = [sound.clone(), sound.clone(), sound];
        listed.insert(MANIFEST.to_owned(), json!(list).to_string().into_bytes());
        unlabeled.remove(LABELS);
        unproven.remove(TEXT);
        for (laid, word) in [(listed, "manifest"), (unlabeled, LABELS), (unproven, TEXT)] {
            let mut files = laid.clone();
            let refusal = complete(&mut files).expect_err(word);
            assert!(refusal.word == word || (refusal.word, &*refusal.place) == ("moved", word));
            assert!(files == laid, "{} files of {}", files.len(), laid.len());
        }
    }

    #[test]
    fn a_holdout_joins_a_development_part_or_is_refused() {
        let sound = development().files();
        let ahead = read(&sound, None).expect("a development part reads alone");
        assert_eq!(ahead.freeze, None);
        for (at_ms, word) in [(101, None), (100, Some("time"))] {
            let laid = holdout().with("/manifest/events/0/at_ms", json!(at_ms));
            let files = laid.files();
            let read = beside(&files, &ahead, &freeze(&files));
            assert_eq!(read.err().map(|refusal| refusal.word), word);
        }
        let files = holdout().files();
        let behind = beside(&files, &ahead, &freeze(&files)).expect("a sound pair");
        for (part, before) in [("holdout", &behind), ("dev", &ahead), ("dev", &behind)] {
            let later = Laid::sound(part, 2_000, ["f7", "f8", "f9"]).files();
            let place = refused(beside(&later, before, &freeze(&later)), "part");
            assert_eq!(place, MANIFEST);
        }
    }

    #[test]
    fn a_holdout_reads_beside_a_freeze_file_of_its_digest_alone() {
        let ahead = read(&development().files(), None).expect("a sound part");
        let files = holdout().files();
        assert_eq!(refused(read(&files, None), "alone"), MANIFEST);
        let faulty = edited(&files, MANIFEST, "/cases", json!(hash(b"")));
        assert_eq!(refused(read(&faulty, None), "cases"), MANIFEST);
        let part = beside(&files, &ahead, &freeze(&files)).expect("a sound pair");
        let freeze = part.freeze.as_ref().expect("the freeze file's hashes");
        assert_eq!(freeze.part, part.digest);
        assert_eq!(freeze.rubric, hash(b"rubric"));
        assert_eq!(freeze.inputs, hash(b"inputs"));
    }

    #[test]
    fn each_rule_of_a_part_is_judged_on_a_holdout_part() {
        let ahead = read(&development().files(), None).expect("a sound part");
        let sound = holdout().files();
        let judged = |files: &Files, word| refused(beside(files, &ahead, &freeze(files)), word);
        for path in ["evidence/hold-0007.txt", "cases/README.md", "notes.txt"] {
            let mut files = sound.clone();
            files.insert(path.to_owned(), Vec::new());
            assert_eq!(judged(&files, "stray"), path);
        }
        judged(&respelled(&sound, LABELS, "left\":0", "left\":1"), "moved");
        let more = r#",{"case":"x","first":false,"repeat_ok":false,"made":null}],"v""#;
        for (word, path, from, to) in [
            ("evidence", "evidence/hold-0001.txt", "tod-sim", " tod-sim"),
            ("case", "cases/hold-0001.json", "\"v\":1}", "\"v\":1} "),
            ("events", LABELS, "],\"v\"", more),
            ("form", LABELS, "\"f5\"", "\"f+3\""),
        ] {
            judged(&relisted(respelled(&sound, path, from, to)), word);
        }
        let to = json!([window(1_020, 1_030), window(1_090, 1_100)]);
        judged(&holdout().with("/manifest/quiet", to).files(), "no-windows");
    }

    fn each_build_holds_40_hex_digits(root: &Path) {
        let text = fs::read(root.join(MANIFEST)).expect("a manifest");
        let manifest: Value = serde_json::from_slice(&text).expect("one object");
        let digit = |byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f');
        for event in manifest["events"].as_array().expect("a list") {
            let build = event["build"].as_str().expect("a text");
            assert!(build.len() == 40 && build.bytes().all(digit), "{event}");
        }
    }

    #[test]
    fn the_development_part_reads_whole_with_its_pinned_counts() {
        const DIGEST: &str = "29b21e0f2501ac367e009a8d6272757275904387e191af473a5f5438b9fdb6c9";
        let root =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/triage-comparison/v1");
        each_build_holds_40_hex_digits(&root);
        let part =
            read(&set::files(&root).expect("the fixture reads"), None).expect("a whole part");
        let defects = &part.labels.defects;
        let families: BTreeSet<_> = defects.iter().map(|defect| &defect.family).collect();
        let counts = [part.manifest.events.len(), defects.len(), families.len()];
        assert_eq!((&*part.digest, counts), (DIGEST, [44, 22, 18]));
        let replayed = read_directory(&root.join("cases"), Memory::Reset, &DoNothing);
        assert_eq!(replayed.expect("the directory replays").cases, counts[0]);
    }

    #[test]
    #[ignore = "writes cases/ and manifest.json into the directory that TOD_COMPARISON_PART names"]
    fn the_derived_files() {
        let root = env::var_os("TOD_COMPARISON_PART").expect("TOD_COMPARISON_PART names a part");
        let root = PathBuf::from(root);
        assert!(root.is_absolute(), "TOD_COMPARISON_PART is relative");
        each_build_holds_40_hex_digits(&root);
        if let Err(error) = fs::create_dir(root.join("cases")) {
            assert_eq!(error.kind(), io::ErrorKind::AlreadyExists, "{error}");
        }
        let mut files = set::files(&root).expect("the directory reads");
        complete(&mut files).expect("the part completes");
        if let Err(refusal) = read(&files, None) {
            assert_eq!(refusal.word, "alone", "{refusal:?}");
        }
        files.retain(|path, _| path == MANIFEST || path.starts_with("cases/"));
        write(&root, &files, fs::File::sync_all).expect("the files stand");
    }
}
