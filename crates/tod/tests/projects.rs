#![cfg(all(feature = "intake-spool", feature = "destination-file"))]

use std::ffi::OsStr;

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
    let read = judged(Some(OsStr::new("acme/alpha:1:a")), cost(CAP)).expect("one project");
    let key = read[0].held_key(&DeliveryKey::new("t-1").expect("a delivery id"));
    let digits = "84a59a741c8e3ad2f08ef2b7b42dd62d97b80915b0ffb7aab6b3037fb6c2ba27";
    assert_eq!(key.as_str(), format!("p-e34aecf15fe84f1e11c304b7/{digits}"));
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

#[cfg(all(feature = "agent", feature = "host-os", feature = "listener-https"))]
#[path = "service/support.rs"]
mod support;

#[cfg(all(feature = "agent", feature = "host-os", feature = "listener-https"))]
#[test]
fn disjoint_public_gains_share_the_data_directory_lease() {
    use std::sync::Arc;
    use support::{Case, START, StandIn, StoreClock};
    use tod::serve::{agent, args, projects::gain, wire};
    use tod_core::ports::record_store::RecordStore;
    use tod_core::ports::wiring::InMemoryPorts;
    use tod_core::records::{Key, SourceId};

    let case = Case::new("disjoint-gains");
    let layout = case.layout();
    let clock = StoreClock::at(START);
    let stand_in = StandIn::serving(&support::keys());
    let names = [
        Some("/opt/agent run --port {port}"),
        None,
        Some("/usr/bin/wrap --user"),
        Some("case.model-1"),
        Some("100"),
        Some("region-a"),
        Some("100000"),
        Some("3"),
        Some("7"),
        None,
    ]
    .map(|value| value.map(Into::into));
    let mut args = args::parse(support::line()).unwrap();
    args.agent = agent::judged(names)
        .unwrap()
        .map(|agent| (agent, Arc::new(std::convert::identity) as agent::OnLaunch));
    let opened = wire::wire(
        &args,
        case.root(),
        &clock.host(),
        &support::no_stops(),
        support::reads(&stand_in),
        support::fns(),
    )
    .expect("the configured root");
    let ports = InMemoryPorts::new(612).worker().ports();
    let ids = (&*ports.clock, &*ports.entropy);
    let run = |name: &str| {
        gain(
            layout.data(),
            ids,
            &judged(Some(OsStr::new(name)), cost(CAP)).unwrap(),
        )
    };
    let alpha = "acme/alpha:60";
    let beta = "acme/beta:60";
    assert_eq!(
        run(alpha),
        Err("the project's data directory could not be locked".into())
    );
    drop(opened);
    assert_eq!(run(beta), Ok(()));
    let mut duplicate = judged(Some(beta.as_ref()), cost(CAP)).unwrap();
    duplicate.extend(judged(Some("acme/beta:1".as_ref()), cost(CAP)).unwrap());
    for _ in 0..2 {
        assert_eq!(
            gain(layout.data(), ids, &duplicate),
            Err("agent: TOD_PROJECTS: one name twice".into())
        );
        duplicate.reverse();
    }
    assert_eq!(
        run(alpha),
        Err("TOD_PROJECTS lacks acme/beta:60, which the root holds".into())
    );
    let store = support::open_records(&layout, &clock);
    for (name, present) in [("acme/alpha", false), ("acme/beta", true)] {
        let key = Key::SourceCursor(SourceId::new(&label(name)).unwrap());
        assert_eq!(store.get(&key).unwrap().is_some(), present);
    }
    drop(store);
    case.finish();
}
