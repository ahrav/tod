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
        LABELS, Laid, MANIFEST, development, freeze, hash, holdout, set, window,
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
        set(&mut value, pointer, to);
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
        for (word, pointer, to) in [
            ("manifest", "/note", json!(1)),
            ("version", "/v", json!(2)),
            ("form", "/shift_ms", json!(45)),
            ("form", "/events/0/case", json!("dev-0002")),
            ("form", "/events/0/seed", json!("01")),
            ("form", "/events/0/build", json!("")),
            ("form", "/events/6/malformed", json!(false)),
            ("order", "/events/1/at_ms", json!(9)),
            ("cases", "/cases", json!(hash(b""))),
        ] {
            let files = edited(&sound, MANIFEST, pointer, to);
            refused(read(&files, None), word);
        }
        for (word, pointer, to) in [
            ("labels", "/note", json!(1)),
            ("version", "/v", json!(2)),
            ("form", "/defects/3/id", json!("4")),
            ("form", "/defects/3/family", json!("f")),
            ("form", "/defects/3/fix", json!("x".repeat(513))),
        ] {
            let files = edited(&sound, LABELS, pointer, to);
            refused(read(&relisted(files), None), word);
        }
        for (word, path, from, to) in [
            ("moved", TEXT, "1 row", "2 row"),
            ("moved", LABELS, "\"left\":0", "\"left\":1"),
            ("manifest", MANIFEST, "\"shift_ms\": null,", ""),
        ] {
            refused(read(&respelled(&sound, path, from, to), None), word);
        }
        for (word, path, from, to) in [
            ("case", CASE, "\"v\":1}", "\"v\":1} "),
            ("case", CASE, "distinct", "duplicate"),
            ("evidence", TEXT, "case sim::i2::a", "case sim::i2::b"),
            ("evidence", TEXT, "failure: I2.a:", "failure: I2.b:"),
        ] {
            let files = relisted(respelled(&sound, path, from, to));
            refused(read(&files, None), word);
        }

        let mut files = sound.clone();
        files.insert("cases/x.json".to_owned(), Vec::new());
        assert_eq!(refused(read(&files, None), "stray"), "cases/x.json");
        files = sound.clone();
        files.remove(CASE);
        assert_eq!(refused(read(&files, None), "moved"), CASE);
        files = sound.clone();
        let other = files["evidence/dev-0002.txt"].clone();
        let one = files.insert(TEXT.to_owned(), other).expect("a text");
        files.insert("evidence/dev-0002.txt".to_owned(), one);
        assert_eq!(
            refused(read(&relisted(files), None), "evidence"),
            "dev-0001"
        );
        for (length, word) in [(65_536, None), (65_537, Some("evidence"))] {
            files = sound.clone();
            files.get_mut(TEXT).expect("a text").resize(length, b'x');
            let read = read(&relisted(files.clone()), None);
            match word {
                Some(word) => drop(refused(read, word)),
                None => assert_eq!(
                    read.expect("a part").manifest.events[0].evidence,
                    files[TEXT]
                ),
            }
        }

        let manifest: Value = serde_json::from_slice(&sound[MANIFEST]).expect("one object");
        let listed = manifest["files"].as_array().expect("a list");
        let malformed = json!({"path": "evidence/dev-0007.txt", "hash": hash(b"")});
        let (left_out, twice) = (listed[1..].to_vec(), [&listed[..1], listed].concat());
        let extra = [&listed[..15], &[malformed], &listed[15..]].concat();
        for listed in [left_out, twice, extra] {
            let mut files = edited(&sound, MANIFEST, "/files", json!(listed));
            files.insert("evidence/dev-0007.txt".to_owned(), Vec::new());
            refused(read(&files, None), "files");
        }

        let ahead = read(&sound, None).expect("a sound part");
        let sound = holdout().files();
        for (word, pointer, to) in [
            ("freeze", "/note", json!(1)),
            ("version", "/v", json!(2)),
            ("form", "/rubric", json!("A".repeat(64))),
            ("form", "/inputs", json!("a".repeat(63))),
            ("frozen", "/part", json!(hash(b"another part"))),
        ] {
            let mut frozen = freeze(&sound);
            beside(&sound, &ahead, &frozen).expect("a sound pair");
            set(&mut frozen, pointer, to);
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
        let part = development().files();
        for stray in ["", "cases/x.json", "cases/more", "evidence/link.txt"] {
            let root = create(Path::new(env!("CARGO_TARGET_TMPDIR")), "comparison");
            write(&root, &part);
            let path = root.join(stray);
            match stray {
                "" => (),
                "cases/more" => fs::create_dir(path).expect("a directory"),
                "evidence/link.txt" => symlink("dev-0001.txt", path).expect("a link"),
                _ => fs::write(path, "{}").expect("a file"),
            }
            let files = set::files(&root).expect("the directory reads");
            fs::remove_dir_all(root).expect("the directory is removed");
            if stray.is_empty() {
                assert_eq!(files, part);
            } else {
                assert_eq!(refused(read(&files, None), "stray"), stray);
            }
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
            ("null-defect", "/events/7/defect", json!(null)),
            ("null-defect", "/events/5/defect", json!("d1")),
            ("made-malformed", "/events/5/made", json!("malformed")),
            ("made-malformed", "/events/6/made", json!("flake")),
            ("unknown-defect", "/events/1/defect", json!("d9")),
            ("repeat-ok", "/events/5/repeat_ok", json!(true)),
            ("repeat-ok", "/events/0/repeat_ok", json!(true)),
            ("two-defects", "/events/7/defect", json!("d2")),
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
        let event = json!({"case": "dev-0007", "at_ms": 70, "build": "b1", "seed": "7",
            "sim_case": "sim::i2::a", "failure": "I2.a"});
        for (word, pointer, to) in [
            ("no-seeds", "/manifest/events/1/build", json!("b4")),
            ("no-causes", "/manifest/events/3/failure", json!("I1.a")),
            ("no-regression", "/labels/defects/2/family", json!("f4")),
            ("no-regression", "/manifest/events/4/build", json!("b1")),
            ("no-flake", "/labels/events/5", label("dev-0006")),
            ("no-windows", "/manifest/quiet", json!([window(90, 100)])),
            ("no-windows", "/manifest/quiet", json!([window(30, 40)])),
            ("no-windows", "/manifest/quiet/1/to_ms", json!(101)),
        ] {
            let files = development().with(pointer, to).files();
            refused(read(&files, None), word);
        }
        let none = development().with("/manifest/events/6", event);
        let none = none.with("/labels/events/6", label("dev-0007"));
        refused(read(&none.files(), None), "no-malformed");
        for (word, made, failure) in [
            ("no-flake", "flake", "I2.a"),
            ("no-malformed", "malformed", ""),
        ] {
            let mut two = development();
            two.push(200, ["b5", "1", failure], "", Some(made));
            refused(read(&two.files(), None), word);
        }
        let mut family = development();
        for seed in 100..105 {
            family.push(200, ["b1", &seed.to_string(), "I2.a"], "d1", None);
        }
        read(&family.files(), None).expect("a family of eight events that are not made");
        family.push(200, ["b1", "105", "I2.a"], "d1", None);
        refused(read(&family.files(), None), "no-cap");
    }

    #[test]
    fn a_window_holds_its_first_millisecond_and_not_its_last() {
        for (from, to, inside) in [
            (40, 50, true),
            (41, 50, false),
            (30, 41, true),
            (30, 40, false),
        ] {
            let laid = development();
            let [event, label] = ["manifest", "labels"].map(|form| &laid.0[form]["events"][3]);
            assert_eq!(
                (&event["at_ms"], &label["first"]),
                (&json!(40), &json!(true))
            );
            let read = read(
                &laid.with("/manifest/quiet/0", window(from, to)).files(),
                None,
            );
            assert_eq!(
                read.err().map(|refusal| refusal.word),
                inside.then_some("no-windows")
            );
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
        let mut again = files.clone();
        complete(&mut again).expect("a complete part completes");
        assert_eq!(again, files);

        let mut laid = development();
        for _ in 0..13 {
            laid.push(200, ["b1", "1", "I2.a"], "d1", Some("repeat"));
        }
        read(&laid.files(), None).expect("a case of sixteen inputs");
        laid.push(200, ["b1", "1", "I2.a"], "d1", Some("repeat"));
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
        for (part, before) in [("holdout", &behind), ("dev", &ahead)] {
            let later = Laid::sound(part, 2_000, ["f7", "f8", "f9"]).files();
            refused(beside(&later, before, &freeze(&later)), "part");
        }
    }

    #[test]
    fn a_holdout_reads_beside_a_freeze_file_of_its_digest_alone() {
        let ahead = read(&development().files(), None).expect("a sound part");
        let files = holdout().files();
        refused(read(&files, None), "alone");
        refused(
            beside(&files, &ahead, &freeze(&development().files())),
            "frozen",
        );
        let part = beside(&files, &ahead, &freeze(&files)).expect("a sound pair");
        let freeze = part.freeze.expect("the freeze file's hashes");
        assert_eq!([freeze.part, freeze.rubric], [part.digest, hash(b"rubric")]);
        assert_eq!(freeze.inputs, hash(b"inputs"));
    }

    #[test]
    #[ignore = "writes cases/ and manifest.json into the directory that TOD_COMPARISON_PART names"]
    fn the_derived_files() {
        let root = env::var_os("TOD_COMPARISON_PART").expect("TOD_COMPARISON_PART names a part");
        let root = PathBuf::from(root);
        fs::create_dir_all(root.join("cases")).expect("the directory of the cases");
        let mut files = set::files(&root).expect("the directory reads");
        complete(&mut files).expect("the part completes");
        if let Err(refusal) = read(&files, None) {
            assert_eq!(refusal.word, "alone", "{refusal:?}");
        }
        files.retain(|path, _| path == MANIFEST || path.starts_with("cases/"));
        write(&root, &files);
    }
}
