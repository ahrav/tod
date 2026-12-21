//! `Connector` reads one resource of an outside source per call.

use std::collections::BTreeMap;
use std::sync::{Mutex, MutexGuard, PoisonError};

use crate::records::{ConnectorName, Locator, TextError, Timestamp};
use crate::retention::Content;

/// A half-open span `[from, to)` of source time, with `from` before `to`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Window {
    from: Timestamp,
    to: Timestamp,
}

impl Window {
    #[must_use]
    pub fn new(from: Timestamp, to: Timestamp) -> Option<Self> {
        (from < to).then_some(Self { from, to })
    }

    #[must_use]
    pub const fn from(&self) -> Timestamp {
        self.from
    }

    #[must_use]
    pub const fn to(&self) -> Timestamp {
        self.to
    }

    #[must_use]
    pub fn holds(&self, other: &Self) -> bool {
        self.from <= other.from && other.to <= self.to
    }
}

/// A source's opaque token for the state an answer read: 1 to `MAX_LEN` bytes, compared for equality alone.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Revision(String);

impl Revision {
    pub const MAX_LEN: usize = 256;

    pub fn new(text: &str) -> Result<Self, TextError> {
        if text.is_empty() {
            Err(TextError::Empty)
        } else if text.len() > Self::MAX_LEN {
            Err(TextError::TooLong)
        } else {
            Ok(Self(text.to_owned()))
        }
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// What the connector knew of its view's age.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Freshness {
    /// The connector knew that its view was behind the source.
    Behind,
    /// The connector leaves the age of its view unspecified.
    Unstated,
}

/// How much of the resource asked an answer holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cover {
    /// What the source held inside the window asked, or the whole resource for a read with no window.
    Whole(Freshness),
    /// What the source held inside the stated window, which lies inside the window asked; the rest of the window
    /// asked is the gap. For a read with no window, `Part` states only that the content is partial.
    Part(Freshness),
    /// The source refused the read.
    Denied,
    /// The connector could not reach the source.
    Unavailable,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Read {
    pub resource: Locator,
    pub window: Option<Window>,
}

/// An answer under `Whole` or `Part` carries a content and may carry a window and a revision. An answer under
/// `Denied` or `Unavailable` carries the reference and the observation time alone.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Answer {
    reference: Locator,
    observed: Timestamp,
    cover: Cover,
    window: Option<Window>,
    revision: Option<Revision>,
    content: Option<Content>,
}

impl Answer {
    #[must_use]
    pub const fn whole(
        reference: Locator,
        observed: Timestamp,
        freshness: Freshness,
        window: Option<Window>,
        revision: Option<Revision>,
        content: Content,
    ) -> Self {
        let cover = Cover::Whole(freshness);
        Self::build(reference, observed, cover, window, revision, Some(content))
    }

    #[must_use]
    pub const fn part(
        reference: Locator,
        observed: Timestamp,
        freshness: Freshness,
        window: Option<Window>,
        revision: Option<Revision>,
        content: Content,
    ) -> Self {
        let cover = Cover::Part(freshness);
        Self::build(reference, observed, cover, window, revision, Some(content))
    }

    #[must_use]
    pub const fn denied(reference: Locator, observed: Timestamp) -> Self {
        Self::build(reference, observed, Cover::Denied, None, None, None)
    }

    #[must_use]
    pub const fn unavailable(reference: Locator, observed: Timestamp) -> Self {
        Self::build(reference, observed, Cover::Unavailable, None, None, None)
    }

    const fn build(
        reference: Locator,
        observed: Timestamp,
        cover: Cover,
        window: Option<Window>,
        revision: Option<Revision>,
        content: Option<Content>,
    ) -> Self {
        Self {
            reference,
            observed,
            cover,
            window,
            revision,
            content,
        }
    }

    #[must_use]
    pub const fn reference(&self) -> &Locator {
        &self.reference
    }

    #[must_use]
    pub const fn observed(&self) -> Timestamp {
        self.observed
    }

    #[must_use]
    pub const fn cover(&self) -> Cover {
        self.cover
    }

    #[must_use]
    pub const fn window(&self) -> Option<Window> {
        self.window
    }

    #[must_use]
    pub const fn revision(&self) -> Option<&Revision> {
        self.revision.as_ref()
    }

    #[must_use]
    pub const fn content(&self) -> Option<&Content> {
        self.content.as_ref()
    }
}

pub trait Connector: Send + Sync {
    /// 1. Each call reads `read.resource` once and delivers its outcome through the returned `Answer` alone.
    /// 2. Every answer carries `read.resource` as its reference and the connector's observation time.
    /// 3. An empty source answers `Whole` with an empty content, an outage `Unavailable`, and a denial by the
    ///    source `Denied`.
    /// 4. An answer under `Denied` or `Unavailable` carries the reference and the observation time alone.
    /// 5. A connector that knows its view was behind states `Behind`.
    /// 6. The reference identifies the resource asked, and the revision identifies the source's state.
    #[must_use = "an answer dropped unread drops a denial or an outage"]
    fn read(&self, read: &Read) -> Answer;
}

/// Each `fail` call replaces the scripted connector's fault.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fault {
    Denied,
    Down,
    InPart,
    Lag,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Stage {
    Point {
        resource: Locator,
        at: Timestamp,
        bytes: Vec<u8>,
    },
    Clock(Timestamp),
    Fault(Fault),
}

#[derive(Debug)]
pub struct InMemoryConnector {
    name: ConnectorName,
    script: Mutex<Script>,
}

#[derive(Debug)]
struct Script {
    points: BTreeMap<Locator, Vec<(Timestamp, usize, Vec<u8>)>>,
    clock: Timestamp,
    fault: Option<Fault>,
    reads: Vec<Read>,
}

impl InMemoryConnector {
    #[must_use]
    pub const fn new(name: ConnectorName) -> Self {
        let script = Script {
            points: BTreeMap::new(),
            clock: Timestamp::from_millis(0),
            fault: None,
            reads: Vec::new(),
        };
        Self {
            name,
            script: Mutex::new(script),
        }
    }

    pub fn hold(&self, resource: Locator, at: Timestamp, bytes: Vec<u8>) {
        let mut script = self.lock();
        let points = script.points.entry(resource).or_default();
        let (place, ordinal) = (
            points.partition_point(|(time, _, _)| *time <= at),
            points.len() + 1,
        );
        points.insert(place, (at, ordinal, bytes));
    }

    pub fn set_clock(&self, at: Timestamp) {
        self.lock().clock = at;
    }

    pub fn fail(&self, fault: Fault) {
        self.lock().fault = Some(fault);
    }

    #[must_use]
    pub fn reads(&self) -> Vec<Read> {
        self.lock().reads.clone()
    }

    fn lock(&self) -> MutexGuard<'_, Script> {
        self.script.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn revision(&self, count: usize) -> Revision {
        let text = format!("{}@{count}", self.name.as_str());
        Revision::new(&text).expect("a name of at most 64 bytes, `@` and a count fit 256 bytes")
    }
}

impl Connector for InMemoryConnector {
    #[deny(
        clippy::wildcard_enum_match_arm,
        clippy::match_wildcard_for_single_variants
    )]
    fn read(&self, read: &Read) -> Answer {
        let mut script = self.lock();
        script.reads.push(read.clone());
        let (reference, observed) = (read.resource.clone(), script.clock);
        let points = script
            .points
            .get(&read.resource)
            .map_or(&[][..], Vec::as_slice);
        let count = points.len();
        let (part, freshness, through) = match script.fault {
            Some(Fault::Denied) => return Answer::denied(reference, observed),
            Some(Fault::Down) => return Answer::unavailable(reference, observed),
            Some(Fault::InPart) => (true, Freshness::Unstated, count),
            Some(Fault::Lag) => (false, Freshness::Behind, count.saturating_sub(1)),
            None => (false, Freshness::Unstated, count),
        };
        let window = read
            .window
            .map(|asked| if part { first_half(asked) } else { asked });
        let inside =
            |at: Timestamp| window.is_none_or(|window| window.from <= at && at < window.to);
        let bytes = points
            .iter()
            .filter(|(at, ordinal, _)| *ordinal <= through && inside(*at))
            .flat_map(|(_, _, bytes)| bytes.iter().copied())
            .collect();
        let build = if part { Answer::part } else { Answer::whole };
        let (revision, content) = (Some(self.revision(through)), Content::new(bytes));
        build(reference, observed, freshness, window, revision, content)
    }
}

fn first_half(window: Window) -> Window {
    let span = window.to.as_millis() - window.from.as_millis();
    let to = Timestamp::from_millis(window.from.as_millis() + (span - span / 2));
    Window::new(window.from, to).expect("a span of at least 1 ms has a half of at least 1 ms")
}

/// The suite panics at the first broken rule. `stage` places a point, the clock's time or a fault behind
/// `connector`, and a later fault replaces the one held. Distinct `run` values give distinct resource names and
/// tokens. The suite stages `Fault::Down` through `stage`.
pub fn conformance(connector: &dyn Connector, stage: &dyn Fn(Stage), run: u64) {
    let at = Timestamp::from_millis;
    let resource =
        |name: &str| Locator::new(&format!("suite-{run}-{name}")).expect("a short locator");
    let token = format!("canary{run}z");
    let bytes = |text: &str| format!("{text}:{token}").into_bytes();
    let content =
        |texts: &[&str]| Content::new(texts.iter().flat_map(|text| bytes(text)).collect());
    let window = |from, to| Window::new(at(from), at(to)).expect("from lies before to");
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
    let (whole, clock) = (
        Cover::Whole(Freshness::Unstated),
        at(run.saturating_add(1_000)),
    );
    stage(Stage::Clock(clock));
    point("held", 20, "a");
    point("held", 10, "c");
    point("held", 30, "b");
    let held = ask("held", None);
    assert_eq!(
        (
            held.reference(),
            held.observed(),
            held.cover(),
            held.content()
        ),
        (
            &resource("held"),
            clock,
            whole,
            Some(&content(&["c", "a", "b"]))
        ),
        "a held resource reads back whole with its content under the reference asked and the time staged"
    );
    let asked = window(100, 200);
    for (time, text) in [(200, "d"), (199, "c"), (100, "b"), (99, "a")] {
        point("edges", time, text);
    }
    let edges = ask("edges", Some(asked));
    let message = "a read of a window states the window asked";
    assert_eq!(edges.window(), Some(asked), "{message}");
    assert_eq!(
        (edges.cover(), edges.content()),
        (whole, Some(&content(&["b", "c"]))),
        "a read of a window holds the points inside it alone, in time order"
    );
    let nothing = window(300, 400);
    let empty = ask("edges", Some(nothing));
    assert_eq!(
        (empty.cover(), empty.window(), empty.content()),
        (whole, Some(nothing), Some(&Content::new(Vec::new()))),
        "a window that holds nothing reads whole with content of no byte"
    );
    let later = at(run.saturating_add(2_000));
    stage(Stage::Clock(later));
    stage(Stage::Fault(Fault::InPart));
    let part = ask("edges", Some(asked));
    let message = "a source in part answers part with a stated window inside the one asked";
    assert_eq!(part.cover(), Cover::Part(Freshness::Unstated), "{message}");
    let stated = part
        .window()
        .filter(|stated| asked.holds(stated))
        .expect(message);
    let within: Vec<&str> = [(100, "b"), (199, "c")]
        .into_iter()
        .filter(|&(time, _)| stated.from() <= at(time) && at(time) < stated.to())
        .map(|(_, text)| text)
        .collect();
    let message = "a part holds the points inside its stated window alone";
    assert_eq!(part.content(), Some(&content(&within)), "{message}");
    point("lagged", 10, "first");
    point("lagged", 30, "second");
    point("lagged", 40, "outside");
    point("lagged", 20, "third");
    stage(Stage::Fault(Fault::Lag));
    let lag = window(10, 31);
    let lagged = ask("lagged", Some(lag));
    let message = "a stated lag answers whole and behind";
    assert_eq!(lagged.cover(), Cover::Whole(Freshness::Behind), "{message}");
    let message = "a stated lag holds the state before the last hold";
    let before = content(&["first", "second"]);
    assert_eq!(
        (lagged.window(), lagged.content()),
        (Some(lag), Some(&before)),
        "{message}"
    );
    for (fault, cover, message) in [
        (
            Fault::Denied,
            Cover::Denied,
            "a denied read answers denied with no window, revision or content, under the reference asked and the time staged",
        ),
        (
            Fault::Down,
            Cover::Unavailable,
            "an outage answers unavailable with no window, revision or content, under the reference asked and the time staged",
        ),
    ] {
        stage(Stage::Fault(fault));
        let ended = ask("edges", Some(asked));
        let readings = (
            ended.reference(),
            ended.observed(),
            ended.cover(),
            ended.window(),
            ended.revision(),
            ended.content(),
        );
        let expected = (&resource("edges"), later, cover, None, None, None);
        assert_eq!(readings, expected, "{message}");
    }
    for (answer, name, time) in [
        (held, "held", clock),
        (edges, "edges", clock),
        (empty, "edges", clock),
        (part, "edges", later),
        (lagged, "lagged", later),
    ] {
        let stated = (answer.reference(), answer.observed());
        let message = "every answer states the reference asked and the time staged";
        assert_eq!(stated, (&resource(name), time), "{message}");
        let revision = answer.revision().map_or("", Revision::as_str);
        let named = answer.reference().as_str().contains(&token) || revision.contains(&token);
        assert!(
            !named,
            "no reference and no stated revision holds the suite's token"
        );
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;

    const fn at(millis: u64) -> Timestamp {
        Timestamp::from_millis(millis)
    }

    #[test]
    fn a_window_needs_from_before_to_and_holds_the_windows_inside_it() {
        let window = Window::new(at(10), at(20)).expect("10 lies before 20");
        assert_eq!((window.from(), window.to()), (at(10), at(20)));
        assert_eq!(Window::new(at(10), at(10)), None, "from == to");
        assert_eq!(Window::new(at(11), at(10)), None, "from > to");
        let holds =
            |from, to| window.holds(&Window::new(at(from), at(to)).expect("from lies before to"));
        assert!(holds(10, 20) && holds(10, 11) && holds(19, 20) && holds(12, 18));
        assert!(!holds(9, 20) && !holds(10, 21) && !holds(5, 10) && !holds(20, 30));
    }

    #[test]
    fn a_revision_holds_1_to_256_bytes() {
        for len in [1, 256] {
            let text = "r".repeat(len);
            assert_eq!(
                Revision::new(&text).map(|revision| revision.as_str() == text),
                Ok(true)
            );
        }
        assert_eq!(Revision::new(""), Err(TextError::Empty));
        assert_eq!(Revision::new(&"r".repeat(257)), Err(TextError::TooLong));
        let wide = "é".repeat(128);
        let stated = Revision::new(&wide).map(|revision| (revision.as_str() == wide, wide.len()));
        assert_eq!(
            stated,
            Ok((true, 256)),
            "128 two-byte characters fill 256 bytes"
        );
        let over = format!("{wide}r");
        assert_eq!(
            Revision::new(&over),
            Err(TextError::TooLong),
            "the bound counts bytes"
        );
    }

    #[test]
    fn each_constructor_gives_its_readings() {
        let reference = Locator::new("doc-7").expect("a short locator");
        let (window, revision) = (Window::new(at(10), at(20)), Revision::new("rev-3").ok());
        let content = Content::new(b"body".to_vec());
        let readings = |answer: &Answer| {
            let (cover, window) = (answer.cover(), answer.window());
            let held = (answer.revision().cloned(), answer.content().cloned());
            (
                answer.reference().clone(),
                answer.observed(),
                cover,
                window,
                held,
            )
        };
        let held = (revision.clone(), Some(content.clone()));
        let whole = Answer::whole(
            reference.clone(),
            at(5),
            Freshness::Unstated,
            window,
            revision.clone(),
            content.clone(),
        );
        let cover = Cover::Whole(Freshness::Unstated);
        assert_eq!(
            readings(&whole),
            (reference.clone(), at(5), cover, window, held.clone())
        );
        let part = Answer::part(
            reference.clone(),
            at(6),
            Freshness::Behind,
            window,
            revision,
            content,
        );
        let cover = Cover::Part(Freshness::Behind);
        assert_eq!(
            readings(&part),
            (reference.clone(), at(6), cover, window, held)
        );
        for (answer, cover) in [
            (Answer::denied(reference.clone(), at(7)), Cover::Denied),
            (
                Answer::unavailable(reference.clone(), at(7)),
                Cover::Unavailable,
            ),
        ] {
            assert_eq!(
                readings(&answer),
                (reference.clone(), at(7), cover, None, (None, None))
            );
        }
    }

    #[test]
    fn an_answer_prints_no_byte_of_its_content() {
        let token = b"canary-41";
        let answer = |bytes: Vec<u8>| {
            let reference = Locator::new("doc-7").expect("a short locator");
            Answer::whole(
                reference,
                at(5),
                Freshness::Unstated,
                None,
                None,
                Content::new(bytes),
            )
        };
        let text = format!("{:?}", answer(token.to_vec()));
        let hex: String = token.iter().map(|byte| format!("{byte:02x}")).collect();
        let decimal: Vec<String> = token.iter().map(u8::to_string).collect();
        assert!(
            !text.contains("canary"),
            "the text holds no byte of the token"
        );
        assert!(!text.contains(&hex), "the text holds no hex of the token");
        assert!(
            !text.contains(&decimal.join(", ")),
            "the text holds no decimal of the token"
        );
        assert_eq!(
            format!("{:?}", answer(vec![0; token.len()])),
            text,
            "equal lengths print equal texts"
        );
    }

    #[test]
    fn the_port_is_shared_across_threads() {
        fn shared<T: Send + Sync>(_: T) {}
        let name = ConnectorName::new("scripted").expect("a label");
        shared(Arc::new(InMemoryConnector::new(name)) as Arc<dyn Connector>);
    }
}
