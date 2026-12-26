use tod_core::ports::failure_bundles::finding;
use tod_core::records::{ContentHash, EventId, OperationId, Serves, SubjectId};

use crate::hosting::Script;
use crate::seed::Stream;
use crate::{BUILD, INVARIANT, LETTERS, quoted, text};

use std::fmt::Display;

const NOT_REPRODUCED: &str = r#""reproduction":null"#;

#[derive(Clone)]
pub struct Failure {
    pub build: String,
    pub seed: u64,
    pub invariant: String,
    pub artifacts: Vec<String>,
}

impl Failure {
    pub fn draw(stream: &mut Stream) -> Self {
        let mut invariant: Vec<char> = text(stream, INVARIANT, 0, 29).chars().collect();
        invariant.extend(['"', '\\', '<']);
        stream.shuffle(&mut invariant);
        Self {
            build: build(stream),
            seed: stream.draw(),
            invariant: invariant.into_iter().collect(),
            artifacts: (0..stream.between(0, 3)).map(|_| build(stream)).collect(),
        }
    }

    fn finding(&self) -> SubjectId {
        finding(&self.build, self.seed, &self.invariant).expect("a bundle inside its bounds")
    }

    fn body(&self) -> String {
        let artifacts: Vec<_> = self.artifacts.iter().map(|text| quoted(text)).collect();
        format!(
            r#"{{"artifacts":[{}],"invariant":{},"seed":{},"build":{}}}"#,
            artifacts.join(","),
            quoted(&self.invariant),
            self.seed,
            quoted(&self.build)
        )
    }

    pub fn with_another_artifact(&self, stream: &mut Stream) -> Self {
        let mut other = self.clone();
        other.artifacts.insert(0, build(stream));
        other
    }

    pub fn at_another_build(&self) -> Self {
        let mut other = self.clone();
        let last = if other.build.ends_with('a') { "b" } else { "a" };
        other.build.replace_range(other.build.len() - 1.., last);
        other
    }
}

fn build(stream: &mut Stream) -> String {
    text(stream, LETTERS, 1, 1) + &text(stream, BUILD, 0, 31)
}

#[test]
fn drawn_invariants_include_all_three_special_bytes_within_32_bytes() {
    let mut stream = Stream::new(0, "drawn_invariants");
    for _ in 0..128 {
        let invariant = Failure::draw(&mut stream).invariant;
        assert!(invariant.len() <= 32, "{invariant:?}");
        for required in ['"', '\\', '<'] {
            assert!(
                invariant.contains(required),
                "{invariant:?} lacks {required}"
            );
        }
    }
}

pub struct Drawn {
    pub key: String,
    pub envelope: String,
    pub failure: Option<Failure>,
    pub script: Option<Script>,
    pub cause: Option<String>,
}

impl Drawn {
    pub fn of(stream: &mut Stream, failure: Option<&Failure>) -> Self {
        let key = format!("run-{:016x}", stream.draw());
        let body = failure.map_or("null".into(), Failure::body);
        Self {
            envelope: format!(r#"{{"v":1,"feed":"dst","id":"{key}","body":{body}}}"#),
            key,
            failure: failure.cloned(),
            script: None,
            cause: None,
        }
    }

    pub fn said_quiet(stream: &mut Stream, failure: &Failure) -> Self {
        let script = script(stream, r#"{"act":"quiet"}"#.into());
        Self {
            script: Some(script),
            ..Self::of(stream, Some(failure))
        }
    }

    pub fn said_new(stream: &mut Stream, failure: &Failure) -> Self {
        let cause = text(stream, INVARIANT, 1, 64);
        let document = format!(r#"{{"act":"new","cause":{}}}"#, quoted(&cause));
        Self {
            script: Some(script(stream, document)),
            cause: Some(cause),
            ..Self::of(stream, Some(failure))
        }
    }

    pub fn unrelated(stream: &mut Stream) -> Vec<Self> {
        let count = stream.between(0, 2);
        let drawn = (0..count).map(|_| {
            let failure = Failure::draw(stream);
            if stream.chance() {
                Self::said_quiet(stream, &failure)
            } else {
                Self::said_new(stream, &failure)
            }
        });
        drawn.collect()
    }

    fn failure(&self) -> &Failure {
        self.failure.as_ref().expect("a bundle")
    }

    pub fn script(&self) -> &Script {
        self.script.as_ref().expect("a script")
    }

    pub fn serves(&self) -> Serves {
        let failure = self.failure.as_ref();
        failure.map_or(Serves::Goal, |failure| Serves::Finding(failure.finding()))
    }

    fn opened(&self, verdict: &str, event: impl Display) -> String {
        let payload = hex(ContentHash::of(self.envelope.as_bytes()).as_bytes());
        format!(
            r#"{{"verdict":"{verdict}","v":1,"delivery":{{"key":"{}","event":"{event}","payload":"{payload}"}}"#,
            self.key
        )
    }

    pub fn report(&self, event: impl Display) -> String {
        let failure = self.failure();
        format!(
            r#"{},"finding":"{}","observed":{{"build":{},"seed":{},"invariant":{}}},"reproduction":null,"suspected_cause":{}}}"#,
            self.opened("new", event),
            failure.finding(),
            quoted(&failure.build),
            failure.seed,
            quoted(&failure.invariant),
            quoted(self.cause.as_ref().expect("a cause"))
        )
    }

    pub fn reproduced<E: Display>(&self, event: E, replay: (impl Display, E, u8)) -> String {
        let (job, completion, exit) = replay;
        let stated =
            format!(r#""reproduction":{{"job":"{job}","event":"{completion}","exit":{exit}}}"#);
        let report = self.report(event);
        assert_eq!(report.matches(NOT_REPRODUCED).count(), 1, "{report}");
        report.replace(NOT_REPRODUCED, &stated)
    }

    /// The bytes that the sandbox port's version 1, the drawn build and the drawn seed give.
    pub fn command(&self) -> Vec<u8> {
        let failure = self.failure();
        let words = format!("{} {}", failure.build, failure.seed);
        [b"\x01", words.as_bytes()].concat()
    }

    pub fn repeat(&self, event: EventId, report: OperationId) -> String {
        let (opened, found) = (self.opened("repeat", event), self.failure().finding());
        let report = hex(report.as_bytes());
        format!(
            r#"{opened},"ground":"same-key","finding":"{found}","repeats":{{"finding":"{found}","operation":"{report}"}}}}"#
        )
    }

    pub fn quiet(&self, event: EventId, ground: &str) -> String {
        format!(r#"{},"ground":"{ground}"}}"#, self.opened("quiet", event))
    }
}

fn script(stream: &mut Stream, document: String) -> Script {
    let bodies = (0..stream.between(1, 3)).map(|_| {
        let words = format!("{:x} {}", stream.draw(), text(stream, INVARIANT, 0, 64));
        words.into_bytes()
    });
    Script {
        bodies: bodies.collect(),
        document,
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}
