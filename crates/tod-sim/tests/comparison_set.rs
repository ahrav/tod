#[path = "support/bundle_directory.rs"]
mod bundle_directory;
#[path = "support/comparison_part.rs"]
mod comparison_part;

mod comparison {
    use std::os::unix::fs::symlink;
    use std::path::{Path, PathBuf};
    use std::{env, fs};

    use serde_json::{Value, json};
    use tod_sim::comparison::set::{self, Files, Part, Refusal, complete, read};

    use crate::bundle_directory::create;
    use crate::comparison_part::{
        LABELS, Laid, MANIFEST, development, freeze, hash, holdout, put, window,
    };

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
        for (word, path, pointer, to) in [
            ("manifest", MANIFEST, "/note", json!(1)),
            ("manifest", MANIFEST, "/events/0/note", json!(1)),
            ("manifest", MANIFEST, "/quiet/0/note", json!(1)),
            ("manifest", MANIFEST, "/files/0/note", json!(1)),
            ("version", MANIFEST, "/v", json!(2)),
            ("form", MANIFEST, "/shift_ms", json!(45)),
            ("form", MANIFEST, "/events/0/case", json!("dev-0002")),
            ("form", MANIFEST, "/events/0/seed", json!("01")),
            ("form", MANIFEST, "/events/0/build", json!("")),
            ("form", MANIFEST, "/events/0/malformed", json!(true)),
            ("form", MANIFEST, "/events/6/malformed", json!(false)),
            ("order", MANIFEST, "/events/1/at_ms", json!(9)),
            ("cases", MANIFEST, "/cases", json!(hash(b""))),
            ("labels", LABELS, "/note", json!(1)),
            ("labels", LABELS, "/defects/0/note", json!(1)),
            ("labels", LABELS, "/events/0/note", json!(1)),
            ("labels", LABELS, "/agreement/note", json!(1)),
            ("labels", LABELS, "/agreement/first/note", json!(1)),
            ("version", LABELS, "/v", json!(2)),
            ("form", LABELS, "/defects/3/id", json!("4")),
            ("form", LABELS, "/defects/3/family", json!("fx")),
            ("form", LABELS, "/defects/3/family", json!("f03")),
            ("form", LABELS, "/defects/3/fix", json!("")),
            ("form", LABELS, "/defects/3/fix", json!("x".repeat(513))),
        ] {
            let files = relisted(edited(&sound, path, pointer, to));
            refused(read(&files, None), word);
        }
        for (word, path, from, to) in [
            ("labels", LABELS, "\"made\":\"flake\",", ""),
            ("case", CASE, "\"v\":1}", "\"v\":1} "),
            ("evidence", TEXT, "case sim::i2::a", "case sim::i2::b"),
            ("evidence", TEXT, "failure: I2.a:", "failure: I2.a, I2.b:"),
        ] {
            let files = relisted(respelled(&sound, path, from, to));
            refused(read(&files, None), word);
        }
        for failure in ["I6.c: 1 row", "I6.c\nwords"] {
            let laid = development().with("/manifest/events/8/failure", json!(failure));
            refused(read(&laid.files(), None), "evidence");
        }
        let text = respelled(&sound, TEXT, "1 row", "2 row");
        let labels = respelled(&sound, LABELS, "\"left\":0", "\"left\":1");
        let mut absent = sound.clone();
        absent.remove(CASE);
        for (files, path) in [(text, TEXT), (labels, LABELS), (absent, CASE)] {
            assert_eq!(refused(read(&files, None), "moved"), path);
        }

        let mut files = sound.clone();
        let other = files["evidence/dev-0002.txt"].clone();
        let one = files.insert(TEXT.to_owned(), other).expect("a text");
        files.insert("evidence/dev-0002.txt".to_owned(), one);
        let place = refused(read(&relisted(files), None), "evidence");
        assert_eq!(place, "dev-0001");
        let read_at = |length| {
            let mut files = sound.clone();
            files.get_mut(TEXT).expect("a text").resize(length, b'x');
            read(&relisted(files), None)
        };
        read_at(65_536).expect("a text at the bound");
        refused(read_at(65_537), "evidence");

        let manifest: Value = serde_json::from_slice(&sound[MANIFEST]).expect("one object");
        let listed = manifest["files"].as_array().expect("a list");
        let left_out = listed[..listed.len() - 1].to_vec();
        let twice = [&listed[..1], &listed[..1], &listed[2..]].concat();
        let malformed = json!({"path": "evidence/dev-0007.txt", "hash": hash(b"")});
        let extra = [&listed[..15], &[malformed], &listed[15..]].concat();
        for listed in [left_out, twice, extra] {
            let files = edited(&sound, MANIFEST, "/files", json!(listed));
            refused(read(&files, None), "files");
        }

        let ahead = read(&sound, None).expect("a sound part");
        let held = |(id, text): (&String, &Vec<u8>)| sound[&format!("evidence/{id}.txt")] == *text;
        assert!(ahead.evidence.len() == 8 && ahead.evidence.iter().all(held));
        let sound = holdout().files();
        let unshifted = edited(&sound, MANIFEST, "/shift_ms", json!(null));
        refused(read(&unshifted, None), "form");
        for (word, pointer, to) in [
            ("freeze", "/note", json!(1)),
            ("version", "/v", json!(2)),
            ("form", "/rubric", json!("A".repeat(64))),
            ("form", "/inputs", json!("a".repeat(63))),
            ("frozen", "/part", json!(hash(b"another part"))),
        ] {
            let mut frozen = freeze(&sound);
            put(&mut frozen, pointer, to);
            refused(beside(&sound, &ahead, &frozen), word);
        }
        for (word, pointer, to) in [
            ("family", "/labels/defects/1/family", json!("f3")),
            ("time", "/manifest/events/0/at_ms", json!(99)),
        ] {
            let files = holdout().with(pointer, to).files();
            refused(beside(&files, &ahead, &freeze(&files)), word);
        }
    }

    #[test]
    fn a_listed_file_s_hash_is_judged_ahead_of_its_parse() {
        let mut files = development().files();
        files.insert(LABELS.to_owned(), b"{".to_vec());
        assert_eq!(refused(read(&files, None), "moved"), LABELS);
        assert_eq!(refused(read(&relisted(files), None), "labels"), "1:1");
    }

    fn write(root: &Path, files: &Files) {
        for (path, text) in files {
            let path = root.join(path);
            fs::create_dir_all(path.parent().expect("a directory")).expect("the directory");
            fs::write(path, text).expect("a file");
        }
    }

    #[test]
    fn a_stray_file_of_a_directory_is_refused() {
        let mut part = development().files();
        part.insert("README.md".to_owned(), b"the part's counts".to_vec());
        read(&part, None).expect("a part with its README");
        for (path, kind, word) in [
            ("cases/x.json", "file", "stray"),
            ("more", "directory", "stray"),
            ("cases/more", "directory", "stray"),
            ("README.md", "directory", "stray"),
            ("evidence/link.txt", "link", "stray"),
            ("evidence/dev-0003.txt", "link", "moved"),
        ] {
            let root = create(Path::new(env!("CARGO_TARGET_TMPDIR")), "comparison");
            write(&root, &part);
            assert_eq!(set::files(&root).expect("the directory reads"), part);
            let entry = root.join(path);
            if part.contains_key(path) {
                fs::remove_file(&entry).expect("the file is removed");
            }
            match kind {
                "file" => fs::write(entry, "{}").expect("a file"),
                "directory" => fs::create_dir(entry).expect("a directory"),
                _ => symlink("dev-0001.txt", entry).expect("a link"),
            }
            let files = set::files(&root).expect("the directory reads");
            fs::remove_dir_all(root).expect("the directory is removed");
            let place = refused(read(&files, None), word);
            assert_eq!(place.trim_end_matches('/'), path);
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
        for (word, pointer, to) in [
            ("events", "/events/0/case", json!("dev-0002")),
            ("events", "/events", json!(events[..8])),
            ("null-defect", "/events/1/defect", json!(null)),
            ("null-defect", "/events/7/defect", json!(null)),
            ("null-defect", "/events/5/defect", json!("d1")),
            ("null-defect", "/events/6/defect", json!("d1")),
            ("made-malformed", "/events/5/made", json!("malformed")),
            ("made-malformed", "/events/6/made", json!("flake")),
            ("unknown-defect", "/events/1/defect", json!("d9")),
            ("repeat-ok", "/events/5/repeat_ok", json!(true)),
            ("repeat-ok", "/events/0/repeat_ok", json!(true)),
            ("two-defects", "/events/7/defect", json!("d2")),
            ("made-repeat", "/events/0/made", json!("repeat")),
            ("made-repeat", "/events/1/made", json!("repeat")),
            ("defect-twice", "/defects", more("d1")),
            ("no-event", "/defects", more("d9")),
            ("no-first", "/events/3/first", json!(false)),
            ("two-firsts", "/events/7/first", json!(true)),
            ("late-first", "/events", late),
        ] {
            let files = edited(&sound.files(), LABELS, pointer, to);
            refused(read(&relisted(files), None), word);
        }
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
            refused(read(&files, None), word);
        }
        let none = development().with("/manifest/events/6", event("dev-0007", 70, "7"));
        let none = none.with("/labels/events/6", label("dev-0007"));
        refused(read(&none.files(), None), "no-malformed");
        for (word, made) in [("no-flake", "flake"), ("no-malformed", "malformed")] {
            let mut two = development();
            two.push(200, ["b5", "5", "I2.a"], None, Some(made));
            refused(read(&two.files(), None), word);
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

        let mut again = files.clone();
        complete(&mut again).expect("a complete part completes");
        assert_eq!(again, files);
        let mut laid = development();
        for _ in 0..13 {
            laid.push(200, ["b1", "1", "I2.a"], Some("d1"), Some("repeat"));
        }
        read(&laid.files(), None).expect("a case of sixteen inputs");
        laid.push(200, ["b1", "1", "I2.a"], Some("d1"), Some("repeat"));
        let refusal = laid.completed().expect_err("a case of seventeen inputs");
        assert_eq!((refusal.word, &*refusal.place), ("case", "dev-0023"));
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
            refused(beside(&later, before, &freeze(&later)), "part");
        }
    }

    #[test]
    fn a_holdout_reads_beside_a_freeze_file_of_its_digest_alone() {
        let ahead = read(&development().files(), None).expect("a sound part");
        let files = holdout().files();
        refused(read(&files, None), "alone");
        let faulty = edited(&files, MANIFEST, "/cases", json!(hash(b"")));
        refused(read(&faulty, None), "cases");
        let part = beside(&files, &ahead, &freeze(&files)).expect("a sound pair");
        let freeze = part.freeze.expect("the freeze file's hashes");
        assert_eq!([freeze.part, freeze.rubric], [part.digest, hash(b"rubric")]);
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

    #[test]
    #[ignore = "writes cases/ and manifest.json into the directory that TOD_COMPARISON_PART names"]
    fn the_derived_files() {
        let root = env::var_os("TOD_COMPARISON_PART").expect("TOD_COMPARISON_PART names a part");
        let root = PathBuf::from(root);
        assert!(root.is_absolute(), "TOD_COMPARISON_PART is relative");
        let _ = fs::create_dir(root.join("cases"));
        let mut files = set::files(&root).expect("the directory reads");
        complete(&mut files).expect("the part completes");
        if let Err(refusal) = read(&files, None) {
            assert_eq!(refusal.word, "alone", "{refusal:?}");
        }
        files.retain(|path, _| path == MANIFEST || path.starts_with("cases/"));
        write(&root, &files);
    }
}
