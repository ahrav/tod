#![cfg(all(feature = "intake-spool", feature = "destination-file"))]

use std::ffi::OsStr;

use tod::serve::projects::{judged, label};
use tod_core::records::Cost;

const CAP: u64 = 100;

fn cost(billionths: u64) -> Cost {
    Cost::from_billionths(billionths)
}

#[test]
fn a_text_of_the_name_is_admitted_exactly_in_its_form() {
    let part = "p".repeat(100);
    let longest = format!("{part}/{part}:7");
    let eight = (0..8).map(|at| format!("acme/p{at}:1"));
    let eight = eight.collect::<Vec<_>>().join(" ");
    let numbered: Vec<String> = (0..8).map(|at| format!("acme/p{at}")).collect();
    type Entries<'a> = Vec<(&'a str, u64)>;
    let admitted: [(&str, u64, Entries<'_>); 6] = [
        ("acme/alpha:5", 5, vec![("acme/alpha", 5)]),
        (
            "Acme-1/al.pha_2:60 acme/beta:40",
            CAP,
            vec![("Acme-1/al.pha_2", 60), ("acme/beta", 40)],
        ),
        (
            "acme/alpha:1 acme/Alpha:1",
            CAP,
            vec![("acme/alpha", 1), ("acme/Alpha", 1)],
        ),
        (&longest, CAP, vec![(&longest[..201], 7)]),
        (
            &eight,
            8,
            numbered.iter().map(|name| (name.as_str(), 1)).collect(),
        ),
        (
            "acme/alpha:18446744073709551615",
            u64::MAX,
            vec![("acme/alpha", u64::MAX)],
        ),
    ];
    for (text, cap, entries) in admitted {
        let read = judged(Some(OsStr::new(text)), cost(cap)).expect(text);
        let read = read
            .iter()
            .map(|project| (project.name(), project.share().billionths()));
        assert_eq!(read.collect::<Vec<_>>(), entries, "{text}");
    }
    assert_eq!(judged(None, cost(CAP)), Ok(Vec::new()), "the name unset");
    let long = format!("{part}q/b:1");
    let behind = format!("a/{part}q:1");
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
        "a/b:1:word",
        "a/b:1:",
        ":1",
        &long,
        &behind,
    ];
    for text in formless {
        refused(text, CAP, "outside its form");
    }
    refused(&format!("{eight} acme/p8:1"), CAP, "more than 8 entries");
    refused("a/b:1 a/c:1 a/b:2", CAP, "one name twice");
    let over = "the shares sum to more than TOD_SPEND_CAP";
    refused("a/b:60 a/c:41", CAP, over);
    refused("a/b:18446744073709551615 a/c:1", u64::MAX, over);
}

fn refused(text: &str, cap: u64, found: &str) {
    let line = format!("agent: TOD_PROJECTS: {found}");
    assert_eq!(
        judged(Some(OsStr::new(text)), cost(cap)),
        Err(line),
        "{text}"
    );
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

#[cfg(not(feature = "agent"))]
#[test]
fn the_name_on_a_service_with_no_agent_reads_the_landed_refusal() {
    use tod::serve::agent::{self, Names};
    let mut names = Names::default();
    names[9] = Some("acme/alpha:1".into());
    let found = "agent: the feature agent: absent from this build";
    assert_eq!(agent::judged(names), Err(found.to_owned()));
}
