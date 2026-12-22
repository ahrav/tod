//! `further` supplements `tod_core::ports::connector::conformance` with `Connector` read checks for clock
//! advancement, resource isolation, and window coverage.

use tod_core::ports::connector::{Answer, Connector, Cover, Fault, Freshness, Read, Stage, Window};
use tod_core::records::{Locator, Timestamp};
use tod_core::retention::Content;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Lay {
    Stage(Stage),
    /// The source returns a garbled reply to each later read.
    Unreadable,
    /// Each later read advances the source's clock by this many milliseconds between the request's arrival and the
    /// reply; `During(0)` stops the advance.
    During(u64),
}

pub const INSIDE_A_READ: &str = "the source's time moves inside a read";
pub const UNREADABLE: &str = "a garbled reply";

/// `further` panics at the first broken rule and returns the rows whose control `lay` declined with `false`.
/// A fault that `lay` placed stays until the next one, so the rows with no fault come first.
pub fn further(
    connector: &dyn Connector,
    lay: &dyn Fn(Lay) -> bool,
    run: u64,
) -> Vec<&'static str> {
    let at = Timestamp::from_millis;
    let resource =
        |name: &str| Locator::new(&format!("rows-{run}-{name}")).expect("a short locator");
    let token = format!("canary:{run}z");
    let bytes = |text: &str| format!("{text}:{token}").into_bytes();
    let content =
        |texts: &[&str]| Content::new(texts.iter().flat_map(|text| bytes(text)).collect());
    let window = |from, to| Window::new(at(from), at(to)).expect("from lies before to");
    let stage = |stage: Stage| assert!(lay(Lay::Stage(stage)), "the factory lays every stage");
    let point = |name: &str, time: u64, text: &str| {
        stage(Stage::Point {
            resource: resource(name),
            at: at(time),
            bytes: bytes(text),
        });
    };
    let ask = |name: &str, window| {
        connector.read(&Read {
            resource: resource(name),
            window,
        })
    };
    let read = |answer: &Answer| (answer.cover(), answer.window(), answer.content().cloned());
    let (whole, behind) = (
        Cover::Whole(Freshness::Unstated),
        Cover::Whole(Freshness::Behind),
    );
    let offset = run.min(u64::MAX - 400_000_000);
    let clock = at(offset + 200_000_000);
    let mut declined = Vec::new();
    stage(Stage::Clock(clock));

    point("clocked", 10, "a");
    if lay(Lay::During(500)) {
        let first = ask("clocked", None);
        let message = "an answer states a time no later than the source's read of its state";
        assert_eq!(first.observed(), clock, "{message}");
        assert_eq!(first.content(), Some(&content(&["a"])), "{message}");
        let second = ask("clocked", None);
        let moved = at(offset + 200_000_500);
        let message = "the next read states the time the first read's source reached";
        assert_eq!(second.observed(), moved, "{message}");
        assert!(lay(Lay::During(0)), "a factory that moves the time ends it");
        stage(Stage::Clock(clock));
    } else {
        declined.push(INSIDE_A_READ);
    }

    point("near", 10, "x");
    point("nearer", 20, "y");
    point("NEAR", 30, "z");
    for (name, text) in [("near", "x"), ("nearer", "y"), ("NEAR", "z")] {
        let named = ask(name, None);
        let message = "a read holds the points of the resource asked alone";
        assert_eq!(
            (named.reference(), named.cover(), named.content()),
            (&resource(name), whole, Some(&content(&[text]))),
            "{message}: {name}"
        );
    }

    point("all", 110, "a");
    point("all", 150, "b");
    let asked = window(100, 200);
    let all = ask("all", Some(asked));
    assert_eq!(
        read(&all),
        (whole, Some(asked), Some(content(&["a", "b"]))),
        "a window that holds every point of its resource is stated as asked"
    );

    for (name, from, span) in [("minute", 61_000, 60_000), ("day", 90_061_001, 86_400_000)] {
        let to = from + span;
        for (time, text) in [
            (from - 500, "before"),
            (from, "first"),
            (to - 1, "last"),
            (to, "after"),
        ] {
            point(name, time, text);
        }
        let asked = window(from, to);
        let long = ask(name, Some(asked));
        assert_eq!(
            read(&long),
            (whole, Some(asked), Some(content(&["first", "last"]))),
            "a long window is stated as asked and holds the points inside it alone: {name}"
        );
    }

    let big = vec![b'k'; 70_001];
    stage(Stage::Point {
        resource: resource("big"),
        at: at(10),
        bytes: big.clone(),
    });
    let long = ask("big", None);
    assert_eq!(
        (long.cover(), long.content()),
        (whole, Some(&Content::new(big))),
        "a content of 70,001 bytes reads back whole"
    );

    stage(Stage::Fault(Fault::InPart));
    let cut = ask("all", None);
    assert_eq!(
        cut.cover(),
        Cover::Part(Freshness::Unstated),
        "a source in part answers a read with no window as a part"
    );

    point("once", 10, "only");
    point("twice", 10, "first");
    point("twice", 30, "second");
    stage(Stage::Fault(Fault::Lag));
    let nothing = Content::new(Vec::new());
    for asked in [None, Some(window(0, 100))] {
        let once = ask("once", asked);
        assert_eq!(
            read(&once),
            (behind, asked, Some(nothing.clone())),
            "a lagging view that holds no point yet answers whole and behind with no byte"
        );
    }
    let twice = ask("twice", None);
    assert_eq!(
        read(&twice),
        (behind, None, Some(content(&["first"]))),
        "a lagging read with no window answers whole and behind with the state before the last hold"
    );

    if lay(Lay::Unreadable) {
        let ended = ask("all", Some(asked));
        let readings = (
            ended.reference(),
            ended.observed(),
            ended.cover(),
            ended.window(),
            ended.revision(),
            ended.content(),
        );
        let expected = (
            &resource("all"),
            clock,
            Cover::Unavailable,
            None,
            None,
            None,
        );
        assert_eq!(
            readings, expected,
            "a garbled reply answers unavailable with no window, revision or content"
        );
    } else {
        declined.push(UNREADABLE);
    }
    declined
}
