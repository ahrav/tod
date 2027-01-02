#![cfg(all(feature = "intake-spool", feature = "destination-file"))]

use std::ffi::OsStr;
use std::path::Path;

use tod::serve::projects::{judged, label};
use tod_core::records::{Cost, DeliveryKey};

const CAP: u64 = 100;

fn cost(billionths: u64) -> Cost {
    Cost::from_billionths(billionths)
}

#[test]
fn a_text_of_the_name_is_admitted_exactly_in_its_form() {
    let part = "p".repeat(100);
    let longest = format!("{part}/{part}:7");
    let eight = (0..8).map(|at| format!("acme/p{at}:1:w{at}"));
    let eight = eight.collect::<Vec<_>>().join(" ");
    let numbered: Vec<String> = (0..8).map(|at| format!("acme/p{at}")).collect();
    let words: Vec<String> = (0..8).map(|at| format!("w{at}")).collect();
    let word = "a-9".repeat(21) + "z";
    let worded = format!("acme/alpha:1:{word} acme/beta:1:-");
    type Entries<'a> = Vec<(&'a str, u64, Option<&'a str>)>;
    let admitted: [(&str, u64, Entries<'_>); 7] = [
        ("acme/alpha:5", 5, vec![("acme/alpha", 5, None)]),
        (
            "Acme-1/al.pha_2:60 acme/beta:40:beta",
            CAP,
            vec![
                ("Acme-1/al.pha_2", 60, None),
                ("acme/beta", 40, Some("beta")),
            ],
        ),
        (
            "acme/alpha:1:a acme/Alpha:1:a-",
            CAP,
            vec![("acme/alpha", 1, Some("a")), ("acme/Alpha", 1, Some("a-"))],
        ),
        (
            &worded,
            CAP,
            vec![("acme/alpha", 1, Some(&word)), ("acme/beta", 1, Some("-"))],
        ),
        (&longest, CAP, vec![(&longest[..201], 7, None)]),
        (
            &eight,
            8,
            numbered
                .iter()
                .zip(&words)
                .map(|(name, word)| (name.as_str(), 1, Some(word.as_str())))
                .collect(),
        ),
        (
            "acme/alpha:18446744073709551615",
            u64::MAX,
            vec![("acme/alpha", u64::MAX, None)],
        ),
    ];
    for (text, cap, entries) in admitted {
        let read = judged(Some(OsStr::new(text)), cost(cap)).expect(text);
        let read = read
            .iter()
            .map(|project| (project.name(), project.share().billionths(), project.word()));
        assert_eq!(read.collect::<Vec<_>>(), entries, "{text}");
    }
    assert_eq!(judged(None, cost(CAP)), Ok(Vec::new()), "the name unset");
    let long = format!("{part}q/b:1");
    let behind = format!("a/{part}q:1");
    let past = format!("a/b:1:{word}z");
    let formless = [
        "",
        " ",
        "a/b",
        "a/b:",
        "a/b:0",
        "a/b:+5",
        "a/b:-5",
        "a/b:1.5",
        "a/b: 7",
        "a/b:7 ",
        " a/b:7",
        "a/b:07",
        "a/b:18446744073709551616",
        "a/b:1  a/c:1",
        "ab:1",
        "/b:1",
        "a/:1",
        "a/b/c:1",
        "a/b%:1",
        "a/b\u{e9}:1",
        "a b/c:1",
        "a/b:1:",
        "a/b:1:Word",
        "a/b:1:w.d",
        "a/b:1:w/d",
        "a/b:1:w_d",
        "a/b:1:w%64",
        "a/b:1:w\u{e9}",
        "a/b:1:w:d",
        "a/b::w",
        ":1",
        &long,
        &behind,
        &past,
    ];
    for text in formless {
        refused(text, CAP, "outside its form");
    }
    refused(&format!("{eight} acme/p8:1"), CAP, "more than 8 entries");
    let nine = numbered.iter().map(|name| format!("{name}:1 "));
    let nine = nine.collect::<String>() + "acme/p8:1";
    refused(&nine, CAP, "more than 8 entries");
    refused(&format!("{eight} acme/p8:1:w0"), CAP, "more than 8 entries");
    refused("a/b:1 a/c:1 a/b:2", CAP, "one name twice");
    let over = "the shares sum to more than TOD_SPEND_CAP";
    refused("a/b:60 a/c:41", CAP, over);
    refused("a/b:18446744073709551615 a/c:1", u64::MAX, over);
    let bare = "two entries with no path word";
    refused("a/b:1 a/c:1", CAP, bare);
    refused("a/b:1:w a/c:1 a/d:1:v a/e:1", CAP, bare);
    refused("a/b:1:w a/c:1 a/d:1:w a/e:1", CAP, bare);
    let twice = "one path word twice";
    refused("a/b:1:w a/c:1:w", CAP, twice);
    refused("a/b:1:w a/c:1 a/d:1:v a/e:1:w", CAP, twice);
}

fn refused(text: &str, cap: u64, found: &str) {
    let line = format!("agent: TOD_PROJECTS: {found}");
    assert_eq!(
        judged(Some(OsStr::new(text)), cost(cap)),
        Err(line),
        "{text}"
    );
}

#[test]
fn three_to_eight_entries_with_no_path_word_are_refused_as_two_are() {
    let bare = "two entries with no path word";
    let entries = [
        "a/b:1", "a/c:1", "a/d:1", "a/e:1", "a/f:1", "a/g:1", "a/h:1", "a/i:1",
    ];
    for count in 3..=entries.len() {
        refused(&entries[..count].join(" "), CAP, bare);
    }
    refused("a/b:1 a/c:1:w a/d:1 a/e:1:v a/f:1", CAP, bare);
    refused("a/b:1:w a/c:1 a/d:1 a/e:1 a/f:1:w", CAP, bare);
}

#[cfg(unix)]
#[test]
fn a_value_that_is_no_utf_8_text_is_outside_its_form() {
    use std::os::unix::ffi::OsStrExt;
    let read = judged(Some(OsStr::from_bytes(b"a/b\xff:1")), cost(CAP));
    let line = "agent: TOD_PROJECTS: outside its form".to_owned();
    assert_eq!(read, Err(line));
}

#[test]
fn the_label_of_one_name_is_a_literal_and_the_case_of_a_letter_changes_it() {
    assert_eq!(label("acme/alpha"), "p-e34aecf15fe84f1e11c304b7");
    assert_ne!(label("acme/alpha"), label("acme/Alpha"));
}

#[test]
fn a_held_key_is_the_label_and_the_digits_of_the_id_s_hash() {
    let read = judged(Some(OsStr::new("acme/alpha:1:a acme/beta:1:b")), cost(CAP));
    let read = read.expect("two projects");
    let held = |id: &str| read[0].held_key(&DeliveryKey::new(id).expect("a delivery id"));
    let key = held("t-1");
    let longest = "i".repeat(DeliveryKey::MAX_LEN);
    let second = read[1].held_key(&DeliveryKey::new("t-1").expect("a delivery id"));
    let ids = ["t-1", "t-2", &longest[1..], &longest, second.as_str()];
    let mut keys = ids.map(held).to_vec();
    keys.push(second);
    assert!(keys.iter().all(|key| key.as_str().len() == 91), "{keys:?}");
    let apart: std::collections::BTreeSet<_> = keys.iter().collect();
    assert_eq!(apart.len(), keys.len(), "{keys:?}");
    let digits = "84a59a741c8e3ad2f08ef2b7b42dd62d97b80915b0ffb7aab6b3037fb6c2ba27";
    assert_eq!(key.as_str(), format!("p-e34aecf15fe84f1e11c304b7/{digits}"));
}

fn naming(dir: &Path, text: &str) -> Vec<(String, usize)> {
    let mut found = Vec::new();
    for entry in std::fs::read_dir(dir).expect("a listing") {
        let path = entry.expect("an entry").path();
        if path.is_dir() {
            found.extend(naming(&path, text));
            continue;
        }
        let source = std::fs::read_to_string(&path).expect("a source file");
        let count = source.matches(text).count();
        if count > 0 {
            found.push((path.display().to_string(), count));
        }
    }
    found
}

#[test]
fn the_door_s_list_is_declared_and_made_once_in_the_file_that_builds_the_gate_alone() {
    let sources = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let wire = sources.join("serve/wire.rs").display().to_string();
    assert_eq!(naming(&sources, "Gated("), [(wire.clone(), 2)]);
    for text in ["struct Gated(Vec<", "(bound, Gated(list))"] {
        assert_eq!(naming(&sources, text), [(wire.clone(), 1)], "{text}");
    }
}

#[cfg(not(feature = "agent"))]
#[test]
fn the_name_on_a_service_with_no_agent_reads_the_landed_refusal() {
    use tod::serve::agent::{self, Names};
    let mut names = Names::default();
    names[9] = Some("acme/alpha:1".into());
    let found = "agent: the feature agent: absent from this build";
    assert_eq!(agent::judged(names), Err(found.to_owned()));
}
