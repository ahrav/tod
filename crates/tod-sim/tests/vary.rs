#![cfg(unix)]

#[path = "support/bundle_directory.rs"]
mod bundle_directory;

use std::ffi::OsStr;
use std::iter::zip;
use std::os::unix::ffi::OsStrExt as _;
use std::os::unix::fs::PermissionsExt as _;
use std::path::Path;
use std::process::Command;
use std::{fs, str};

use serde_json::{Value, json};
use tod::triage::envelope::{Typed, decode};
use tod_core::records::ContentHash;
use tod_sim::eval::case::{Pin, hex, pin, read};
use tod_sim::eval::vary::Axis::{self, Detail, Names, Order, Pauses};
use tod_sim::eval::vary::{Files, vary};

const ALL: [Axis; 4] = [Names, Order, Pauses, Detail];
const BUILD: &str = "0123456789abcdef0123456789abcdef01234567";
const PRINT: &str = "case a\nfailure: I2.a: 1 row\nwords: crash\ndigest: 00\n";

fn value(text: &[u8]) -> Value {
    serde_json::from_slice(text).expect("a JSON text")
}

fn text(value: &Value) -> &str {
    value.as_str().unwrap_or_default()
}

fn input(bytes: &[u8]) -> Value {
    let address = hex(ContentHash::of(bytes).as_bytes());
    match str::from_utf8(bytes) {
        Ok(text) => json!({"address": address, "text": text}),
        Err(_) => json!({"address": address, "hex": hex(bytes)}),
    }
}

/// One file of the form. `keeper` is its part and its finding, each left out where it is empty.
fn file(id: &str, label: &str, keeper: [&str; 2], inputs: &[&[u8]]) -> (String, Vec<u8>) {
    let inputs: Vec<Value> = inputs.iter().map(|bytes| input(bytes)).collect();
    let mut file = json!({"v": 1, "id": id, "split": "dev", "label": label, "project": "tod",
        "inputs": inputs, "did": {"verdict": "new"}});
    for (key, text) in zip(["part", "finding"], keeper).filter(|(_, text)| !text.is_empty()) {
        file[key] = json!(text);
    }
    (format!("{id}.json"), file.to_string().into_bytes())
}

fn event(id: &str, build: &str, seed: u64, print: &str) -> String {
    let body = json!({"artifacts": ["runs/a/log"], "binary": "7".repeat(64), "build": build,
        "evidence": print, "invariant": "sim::i2::a I2.a", "seed": seed});
    format!(r#"{{"v":1,"feed":"dst","id":"{id}","body":{body}}}"#)
}

/// The development part with the finding of each case. Where `rich`, each event that has an evidence text holds a
/// binary and that text, with a line that names the build.
fn development(rich: bool) -> Files {
    let part = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/triage-comparison/v1");
    let labels = value(&fs::read(part.join("labels.json")).expect("the labels"));
    let given = |old: &Value| {
        let mut event = value(text(&old["text"]).as_bytes());
        let path = part.join(format!("evidence/{}.txt", text(&event["id"])));
        if let Some(print) = fs::read_to_string(path).ok().filter(|_| rich) {
            let build = format!("\nat {}\nwords:", text(&event["body"]["build"]));
            event["body"]["evidence"] = json!(print.replace("\nwords:", &build));
            event["body"]["binary"] = json!("7".repeat(64));
        }
        input(event.to_string().as_bytes())
    };
    let events = labels["events"].as_array().expect("a list").iter();
    let files = events.map(|event| {
        let name = format!("{}.json", text(&event["case"]));
        let mut file = value(&fs::read(part.join("cases").join(&name)).expect("a case"));
        file["inputs"] = file["inputs"]
            .as_array()
            .expect("a list")
            .iter()
            .map(given)
            .collect();
        file["part"] = json!("dev");
        if let Some(finding) = event["defect"].as_str() {
            file["finding"] = json!(finding);
        }
        (name, file.to_string().into_bytes())
    });
    files.collect()
}

/// A case as its file reads: its label, its part and finding, and the bytes of its inputs.
#[derive(Debug, PartialEq)]
struct Held(&'static str, [Option<Value>; 2], Vec<Vec<u8>>);

impl Held {
    fn of(text: &[u8]) -> Self {
        let mut file = value(text);
        let keeper = ["part", "finding"].map(|key| file.as_object_mut()?.remove(key));
        let case = read(&file.to_string()).expect("a case");
        match pin(&case) {
            Pin::Replayable(inputs) => Self(case.label().word(), keeper, inputs.inputs().to_vec()),
            other => panic!("{other:?}"),
        }
    }

    fn print(&self) -> String {
        text(&value(&self.2[0])["body"]["evidence"]).to_owned()
    }

    /// The build of the case's own event, or an empty text where that event is no bundle.
    fn build(&self) -> String {
        match decode(&self.2[0]) {
            Typed::Bundle { build, .. } => build,
            Typed::Empty | Typed::Neither => String::new(),
        }
    }
}

struct Varied {
    /// Each case by its old id, in its old and its new form, in the new order.
    pairs: Vec<(String, Held, Held)>,
    /// Each new id with its pause.
    order: Vec<(String, Option<u64>)>,
    kept: Value,
}

fn varied(old: &Files, axes: &[Axis], seed: u64) -> Option<Varied> {
    let new = vary(old, axes, seed).ok()?;
    assert!(vary(old, axes, seed).as_ref() == Ok(&new) && new.len() == old.len() + 3);
    let [order, map, kept] = ["order.json", "map.json", "kept.json"].map(|name| value(&new[name]));
    let steps = order.as_array()?.iter();
    let steps = steps.map(|step| (text(&step["id"]).to_owned(), step["pause_ms"].as_u64()));
    let order: Vec<_> = steps.collect();
    let pair = |(id, _): &(String, _)| {
        let (was, _) = map.as_object()?.iter().find(|(_, new)| *new == id)?;
        let held = Held::of(&old[&format!("{was}.json")]);
        Some((
            was.clone(),
            held,
            Held::of(&new[&format!("cases/{id}.json")]),
        ))
    };
    let pairs: Vec<_> = order.iter().filter_map(pair).collect();
    assert!(pairs.len() == old.len() && order.is_sorted());
    Some(Varied { pairs, order, kept })
}

#[test]
fn each_axis_alone_changes_the_cases_that_the_kept_file_names() {
    for (rich, axis) in [false, true]
        .into_iter()
        .flat_map(|rich| ALL.map(|axis| (rich, axis)))
    {
        let old = development(rich);
        let Varied { pairs, order, kept } = varied(&old, &[axis], 7).expect("a result");
        let mut changed = Vec::new();
        for (at, (id, held, new)) in pairs.iter().enumerate() {
            let other = [
                held.2 != new.2,
                old.keys().nth(at) != Some(&format!("{id}.json")),
                order[at].1 > Some(0),
                held.2 != new.2,
            ];
            changed.extend(other[axis as usize].then_some(id));
            let (build, renamed, print) = (held.build(), new.build(), new.print());
            assert_eq!(
                [build.is_empty(), renamed.is_empty()],
                [id == "dev-0041"; 2]
            );
            assert_eq!(build != renamed, axis == Names && id != "dev-0041", "{id}");
            assert!(
                print.is_empty() || print.contains(&format!("\nat {renamed}\n")),
                "{id}"
            );
            assert!(
                build == renamed || !print.contains(&build),
                "{id} holds the old build"
            );
            assert_eq!(
                old.contains_key(&format!("{}.json", order[at].0)),
                axis != Order
            );
        }
        let count = [
            44,
            changed.len().max(1),
            changed.len().max(1),
            if rich { 43 } else { 0 },
        ];
        assert_eq!(kept["counts"], json!({axis.word(): count[axis as usize]}));
        assert_eq!(kept["changed"], json!({axis.word(): changed}));
    }
}

#[test]
fn the_four_axes_together_give_what_each_gives_alone() {
    let old = development(true);
    let run = |axes: &[Axis], seed| varied(&old, axes, seed).expect("a result");
    let (all, other) = (run(&ALL, 11), run(&ALL, 12));
    let [names, order, pauses, detail] = ALL.map(|axis| run(&[axis], 11));
    let ids =
        |run: &Varied| -> Vec<String> { run.order.iter().map(|step| step.0.clone()).collect() };
    let waits = |run: &Varied| -> Vec<_> { run.order.iter().map(|step| step.1).collect() };
    assert!(ids(&all) == ids(&order) && ids(&all) != ids(&other) && waits(&all) == waits(&pauses));
    let waits = waits(&all);
    assert!(
        waits[0] == Some(0)
            && [0, 1_000, 30_000, 300_000]
                .iter()
                .all(|ms| waits.contains(&Some(*ms)))
    );
    for ((id, held, new), moved) in zip(&all.pairs, &order.pairs) {
        assert_eq!(
            (id, new.0, &new.1, new.2.len()),
            (&moved.0, moved.2.0, &held.1, moved.2.2.len())
        );
        let at = names
            .pairs
            .iter()
            .position(|pair| pair.0 == *id)
            .expect("the case");
        let [names, detail] = [&names, &detail].map(|run| &run.pairs[at].2);
        assert_eq!(
            (names.0, detail.0, names.2.len()),
            (held.0, held.0, held.2.len())
        );
        let sent = |held: &Held| value(&held.2[0])["id"].clone();
        assert_eq!((sent(new), new.build()), (sent(names), names.build()));
        let back = |case: &Held| match new.build() {
            build if build.is_empty() => case.print(),
            build => case.print().replace(&build, &held.build()),
        };
        assert_eq!(
            (back(new), back(names)),
            (detail.print(), held.print()),
            "{id}"
        );
    }
}

/// The new order of two cases, each with its label and its count of inputs, at the first seed that turns them.
fn turned(files: [&(String, Vec<u8>); 2]) -> Vec<(String, &'static str, usize)> {
    let files = files.into_iter().cloned().collect();
    let result = (0..64).find_map(|seed| varied(&files, &[Names, Order], seed));
    let pairs = result.expect("a seed turns two cases").pairs.into_iter();
    pairs.map(|(id, _, new)| (id, new.0, new.2.len())).collect()
}

#[test]
fn the_labels_and_the_later_inputs_follow_the_new_order_in_each_scope() {
    let row = |id: &str, label, inputs| (id.to_owned(), label, inputs);
    let part = Vec::from_iter(development(true));
    assert_eq!(
        turned([&part[20], &part[21]]),
        [
            row("dev-0022", "distinct", 1),
            row("dev-0021", "duplicate", 2)
        ]
    );
    assert_eq!(
        turned([&part[0], &part[1]]),
        [
            row("dev-0002", "distinct", 1),
            row("dev-0001", "duplicate", 1)
        ]
    );
    let [one, two, far] =
        [("a", 7), ("b", 7), ("c", 8)].map(|(id, seed)| event(id, BUILD, seed, PRINT));
    let [one, two, far] = [&one, &two, &far].map(|text| text.as_bytes());
    let first = file("a", "distinct", ["p", "d1"], &[one]);
    let mut atlas = value(&file("b", "distinct", ["p", "d1"], &[two]).1);
    atlas["project"] = json!("atlas");
    for (second, label, last) in [
        (
            file("b", "duplicate", ["p", "d1"], &[two, one]),
            "distinct",
            ("duplicate", 2),
        ),
        (
            file("b", "duplicate", ["p", "d1"], &[far]),
            "distinct",
            ("duplicate", 1),
        ),
        (
            file("b", "distinct", ["q", "d1"], &[two]),
            "distinct",
            ("distinct", 1),
        ),
        (
            file("b", "distinct", ["", "d1"], &[two]),
            "distinct",
            ("distinct", 1),
        ),
        (
            ("b.json".to_owned(), atlas.to_string().into_bytes()),
            "distinct",
            ("distinct", 1),
        ),
        (
            file("b", "quiet", ["p", "d1"], &[far]),
            "quiet",
            ("distinct", 1),
        ),
    ] {
        assert_eq!(
            turned([&first, &second]),
            [row("b", label, 1), row("a", last.0, last.1)]
        );
    }
}

#[test]
fn a_build_and_a_directory_move_and_every_other_text_stays() {
    let print = |[one, two]: [&str; 2], ahead: &str| {
        let (own, digits) = ("crates/a/crates/b.rs /srv/mycrates/c.rs", "7".repeat(64));
        format!(
            "case a at seed 7\nfailure: I2.a: {one} at \"{ahead}crates/tod-sim/crates/a.rs:10:5\"\n  \
             settle_under({ahead}crates/b.rs) {own} _{BUILD} 4294967298 alpha {digits} ({two})\n\
             words: {one}-dirty\n"
        )
    };
    let case = |id: &str, event: &str| file(id, "distinct", ["", id], &[event.as_bytes()]);
    let (other, place) = (BUILD.replace('7', "8"), format!("/home/a-1/{BUILD}/tod/"));
    let old = [BUILD, &other].map(|build| event("a", build, 7, &print([BUILD, &other], &place)));
    let files = [case("a", &old[0]), case("b", &old[1])].into();
    let pairs = varied(&files, &[Names], 3).expect("a result").pairs;
    let [one, two] = [0, 1].map(|at| pairs[at].2.build());
    let given = pairs[0].2.print();
    let ahead = given.split('"').nth(1).expect("a path");
    let ahead = ahead.split_once("crates/").expect("a directory").0;
    assert!(ahead.len() == place.len() && ahead != place && !ahead.contains(BUILD) && one != two);
    for (build, (.., new)) in zip([&one, &two], &pairs) {
        assert!(build.len() == 40 && ![BUILD, &other].contains(&&**build));
        assert!(
            build
                .bytes()
                .all(|byte| b"0123456789abcdef".contains(&byte))
        );
        let sent = value(&new.2[0])["id"].take();
        let whole = event(text(&sent), build, 7, &print([&one, &two], ahead));
        assert_eq!(String::from_utf8_lossy(&new.2[0]), whole);
    }
    for (build, ahead) in [
        ("4294967298", "/a/"),
        ("t0r0", "/a/"),
        (BUILD, "my dir/tod/"),
    ] {
        let event = event("a", build, 7, &print([build; 2], ahead));
        let refused = vary(&[case("a", &event)].into(), &[Names], 3);
        assert!(refused.is_err(), "{build} {ahead}");
    }
}

#[test]
fn a_body_that_is_no_bundle_types_as_it_did() {
    let bare = format!(
        r#"{{"v":1,"feed":"dst","id":"a","body":{{"artifacts":[],"build":"{BUILD}","invariant":"i","seed":"07"}}}}"#
    );
    let with = |from: &str, to: &str| bare.replacen(from, to, 1).into_bytes();
    let (longest, longer) = ("i".repeat(256), "i".repeat(257));
    for (bytes, bundle, moves) in [
        (with("", ""), true, true),
        (with(r#""feed""#, r#""n":1, "n":1e400,"feed""#), true, true),
        (with(r#""i""#, &json!(longest).to_string()), true, true),
        (with(r#""i""#, &json!(longer).to_string()), false, true),
        (with(r#","invariant":"i""#, ""), false, true),
        (with(r#""07""#, "7.0"), false, true),
        (with("[]", r#"[""]"#), false, true),
        (with("dst", "issue"), false, true),
        (with(&bare[29..], r#""body":null}"#), false, true),
        (with(r#""seed":"#, r#""seed":7,"seed":"#), false, false),
        (with(r#""feed""#, r#""v":1,"feed""#), false, false),
        (with("}}", "}}x"), false, false),
        (vec![0xff, 0x00], false, false),
        (Vec::new(), false, false),
    ] {
        let files = [file("a", "quiet", ["", ""], &[&bytes])].into();
        let result = varied(&files, &[Names, Detail], 5).expect("a result");
        let (_, held, new) = &result.pairs[0];
        let (sent, shown) = (&new.2[0], String::from_utf8_lossy(&bytes));
        let typed = decode(sent);
        let renamed = typed != decode(&bytes);
        assert_eq!([renamed, *sent != bytes], [bundle, moves], "{shown}");
        assert_eq!(held.build() != new.build(), bundle, "{shown}");
        let back = String::from_utf8_lossy(sent).replace(&new.build(), &held.build());
        assert!(
            !bundle || decode(back.as_bytes()) == decode(&bytes),
            "{shown}"
        );
        assert!(bundle || !moves || sent.ends_with(&bytes[34..]), "{shown}");
    }
}

#[test]
fn a_print_near_its_bound_takes_the_lines_that_fit() {
    for (length, most) in [
        (65_536, 0),
        (65_528, 0),
        (65_527, 1),
        (65_500, 4),
        (100, 40),
    ] {
        let print = format!("{}\nwords: x\nabcdefgh", "a".repeat(length - 18));
        let event = event("a", BUILD, 7, &print);
        let files = [file("a", "distinct", ["", "d"], &[event.as_bytes()])].into();
        for seed in 0..6 {
            let new = varied(&files, &[Detail], seed).expect("a result").pairs[0]
                .2
                .print();
            let rest = new
                .strip_prefix(&print[..length - 17])
                .expect("the block stays");
            let lines: Vec<&str> = rest.split('\n').collect();
            assert!(
                new.len() <= 65_536
                    && lines
                        .iter()
                        .all(|line| ["words: x", "abcdefgh"].contains(line))
            );
            let more = lines.len() - 2;
            assert!(more <= most && (more > 0 || most == 0), "{length}: {more}");
        }
    }
}

/// Starts the word over `files` and the new root `root`, and returns its status and the root's `kept.json`.
fn word(files: &Files, root: &str, flags: &[&[u8]]) -> (Option<i32>, Option<String>) {
    let scratch = bundle_directory::create(Path::new(env!("CARGO_TARGET_TMPDIR")), "vary");
    let (old, new) = (scratch.join("old"), scratch.join(root));
    fs::create_dir(&old).expect("a directory");
    for (name, text) in files {
        fs::write(old.join(name), text).expect("a file");
    }
    let mut command = Command::new(env!("CARGO_BIN_EXE_tod-sim"));
    command.arg("vary").args([&old, &new]);
    command.args(flags.iter().map(|flag| OsStr::from_bytes(flag)));
    let output = command.output().expect("the word runs");
    assert!(
        output.stdout.is_empty() && output.stderr.is_empty(),
        "{output:?}"
    );
    if output.status.success() {
        let root = fs::metadata(&new).expect("the root").permissions();
        assert_eq!(root.mode() & 0o777, 0o700);
        for (name, text) in vary(files, &ALL, 3).expect("a result") {
            assert_eq!(fs::read(new.join(name)).expect("a file"), text);
        }
    }
    let kept = fs::read_to_string(new.join("kept.json")).ok();
    fs::remove_dir_all(scratch).expect("the directory is removed");
    (output.status.code(), kept)
}

#[test]
fn the_word_prints_nothing_and_writes_the_cause_of_a_refusal_into_its_root() {
    let [one, two] = ["a", "b"].map(|id| event(id, BUILD, 7, PRINT));
    let [one, two] = [one.as_bytes(), two.as_bytes()];
    let first = file("a", "distinct", ["p", "d1"], &[one]);
    let second = |part, inputs: &[&[u8]]| file("b", "duplicate", [part, "d1"], inputs);
    let sound: Files = [first.clone(), second("p", &[two, one])].into();
    let all: [&[u8]; 4] = [b"--axes", b"names,order,pauses,detail", b"--seed", b"3"];
    let (status, kept) = word(&sound, "new", &all);
    assert!(status == Some(0) && kept.is_some_and(|kept| kept.contains(r#""pairs":2"#)));
    assert_eq!(
        word(&sound, "old", &all),
        (Some(2), None),
        "a root that stands"
    );
    let bare = Command::new(env!("CARGO_BIN_EXE_tod-sim"))
        .arg("vary")
        .output();
    let bare = bare.expect("the word runs");
    assert!(bare.status.code() == Some(2) && [bare.stdout, bare.stderr].concat().is_empty());
    let edited = |edit: fn(&mut Value)| {
        let mut file = value(&first.1);
        edit(&mut file);
        (first.0.clone(), file.to_string().into_bytes())
    };
    let twice = str::from_utf8(&first.1).expect("a text");
    let twice = twice.replace(r#""finding""#, r#""finding":"d0","finding""#);
    let wide = format!(r#"{{"id":"a","pad":"{}"}}"#, "x".repeat((1 << 22) - 19));
    let wide = file("c", "quiet", ["", ""], &[wide.as_bytes()]);
    assert!(vary(&[wide.clone()].into(), &[Detail], 3).is_ok());
    for (cause, file) in [
        ("c.json: its id", ("c.json".to_owned(), first.1.clone())),
        ("no one object", (first.0.clone(), twice.into_bytes())),
        ("its finding", file("a", "distinct", ["p", ""], &[one])),
        (
            "Unreplayable",
            edited(|file| file["inputs"][0] = json!({"address": "0".repeat(64)})),
        ),
        (
            "Refused",
            edited(|file| file["inputs"][0]["text"] = json!("{}")),
        ),
        ("b.json: its later inputs", second("q", &[two, one])),
        ("b.json: its later inputs", second("p", &[two])),
        ("Oversize(Bytes)", wide),
    ] {
        let mut files = sound.clone();
        files.extend([file]);
        let (status, kept) = word(&files, "new", &all);
        let kept = kept.expect("a kept file");
        assert!(status == Some(2) && kept.contains(cause), "{cause}: {kept}");
    }
    for (axes, root) in [
        (&b"names,tone"[..], true),
        (b"names,names", true),
        (b"\xff", false),
    ] {
        let (status, kept) = word(&sound, "new", &[b"--axes", axes, b"--seed", b"3"]);
        assert_eq!((status, kept.is_some()), (Some(2), root), "{axes:?}");
    }
}
