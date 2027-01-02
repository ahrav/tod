use std::collections::BTreeSet;
use std::fmt::Display;

use serde::{Deserialize, Serialize, Serializer};
use tod_core::records::{
    ContentHash, CorrelationId, DeliveryKey, DestinationId, EffectKind, EventId, OperationId,
    Statement, SubjectId, Task, TaskId,
};

pub(super) const FORM: u8 = 1;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Delivery {
    pub key: DeliveryKey,
    #[serde(serialize_with = "text")]
    pub event: EventId,
    #[serde(serialize_with = "content")]
    pub payload: ContentHash,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Observed {
    pub build: String,
    pub seed: u64,
    pub invariant: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Replay {
    #[serde(serialize_with = "text")]
    pub job: CorrelationId,
    #[serde(serialize_with = "text")]
    pub event: EventId,
    pub exit: u8,
}

#[derive(Serialize)]
#[serde(rename_all = "kebab-case")]
pub(super) enum Ground {
    SameKey,
    Empty,
    Judged,
}

#[derive(Serialize)]
pub(super) struct Repeats {
    #[serde(serialize_with = "text")]
    pub finding: SubjectId,
    #[serde(serialize_with = "operation")]
    pub operation: OperationId,
}

/// `serde_json::to_vec` writes `verdict` first and then the members of the variant in their declared order.
#[derive(Serialize)]
#[serde(tag = "verdict", rename_all = "lowercase")]
pub(super) enum Judgment {
    New {
        v: u8,
        delivery: Delivery,
        #[serde(serialize_with = "text")]
        finding: SubjectId,
        observed: Observed,
        reproduction: Option<Replay>,
        suspected_cause: Option<Statement>,
    },
    Repeat {
        v: u8,
        delivery: Delivery,
        ground: Ground,
        #[serde(serialize_with = "text")]
        finding: SubjectId,
        repeats: Repeats,
    },
    Quiet {
        v: u8,
        delivery: Delivery,
        ground: Ground,
    },
}

/// `serde_json::to_vec` writes the members of `judgment` first, then `home`, `cited`, `by` and `replay`, each where it is
/// set.
#[derive(Serialize)]
struct Placed<'a> {
    #[serde(flatten)]
    judgment: &'a Judgment,
    #[serde(skip_serializing_if = "Option::is_none")]
    home: Option<&'a str>,
    #[serde(skip_serializing_if = "BTreeSet::is_empty")]
    cited: BTreeSet<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    by: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    replay: Option<String>,
}

const SEED: &str = "{seed}";
const REPLAY_MAX: usize = 512;

/// `line` writes the decimal digits of `seed` at each `SEED` of `replay`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Rule {
    replay: Option<String>,
}

impl Rule {
    /// `with_replay` takes at most `REPLAY_MAX` bytes of printable ASCII that hold `SEED`.
    #[must_use]
    pub fn with_replay(text: &str) -> Option<Self> {
        let printable = || text.bytes().all(|byte| matches!(byte, b' '..=b'~'));
        let formed = text.len() <= REPLAY_MAX && printable() && text.contains(SEED);
        formed.then(|| Self {
            replay: Some(text.to_owned()),
        })
    }

    fn line(&self, seed: u64) -> Option<String> {
        let line = self.replay.as_ref()?;
        Some(line.replace(SEED, &seed.to_string()))
    }
}

impl Judgment {
    pub(super) fn kind(&self, task: TaskId) -> EffectKind {
        match self {
            Self::New { .. } => report(),
            Self::Repeat { .. } | Self::Quiet { .. } => verdict(task),
        }
    }

    #[cfg(test)]
    pub(super) fn payload(&self) -> Vec<u8> {
        serde_json::to_vec(self).expect("each member of a judgment has a JSON form")
    }

    pub(super) fn payload_of(
        &self,
        home: Option<&str>,
        repeated: Option<&str>,
        rule: Option<&Rule>,
    ) -> Vec<u8> {
        let (by, replay) = match (self, rule) {
            (Self::New { observed, .. }, Some(rule)) => (Some("rule"), rule.line(observed.seed)),
            _ => (None, None),
        };
        let cited = home.map(|home| [home].into_iter().chain(repeated).collect());
        let placed = Placed {
            judgment: self,
            home,
            cited: cited.unwrap_or_default(),
            by,
            replay,
        };
        serde_json::to_vec(&placed).expect("each member of a judgment has a JSON form")
    }
}

pub(super) fn report() -> EffectKind {
    EffectKind::new("report").expect("a label")
}

pub(super) fn verdict(task: TaskId) -> EffectKind {
    EffectKind::new(&format!("verdict.{task}")).expect("a label of 40 bytes")
}

pub(super) fn own_ids(task: &Task, to: &DestinationId) -> [OperationId; 2] {
    [report(), verdict(task.id)].map(|kind| operation_id(task, &kind, to))
}

/// The id of the wait of `task`'s investigation: `CorrelationId::mint(task.created_at, draw)`, `None` where `created_at` passes
/// 2^48 - 1 ms. The draw is the first 16 bytes, as a big-endian number, of the BLAKE3 digest of the version byte 1 and then two
/// fields, each as its length in 8 little-endian bytes and its bytes: the label `investigation`, and the task's id.
#[must_use]
pub fn investigation_wait(task: &Task) -> Option<CorrelationId> {
    let mut framed = vec![1];
    for field in [&b"investigation"[..], &task.id.to_bytes()] {
        framed.extend((field.len() as u64).to_le_bytes());
        framed.extend(field);
    }
    let mut head = [0; 16];
    head.copy_from_slice(&ContentHash::of(&framed).as_bytes()[..16]);
    CorrelationId::mint(task.created_at, u128::from_be_bytes(head))
}

pub(super) fn operation_id(task: &Task, kind: &EffectKind, to: &DestinationId) -> OperationId {
    OperationId::derive(task.compartment, task.id, task.serves, kind, to)
}

fn text<S: Serializer>(id: &impl Display, to: S) -> Result<S::Ok, S::Error> {
    to.collect_str(id)
}

fn content<S: Serializer>(hash: &ContentHash, to: S) -> Result<S::Ok, S::Error> {
    digits(hash.as_bytes(), to)
}

fn operation<S: Serializer>(id: &OperationId, to: S) -> Result<S::Ok, S::Error> {
    digits(id.as_bytes(), to)
}

fn digits<S: Serializer>(bytes: &[u8; 32], to: S) -> Result<S::Ok, S::Error> {
    let digits: String = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
    to.serialize_str(&digits)
}

#[cfg(test)]
mod tests {
    use tod_core::records::{
        CompartmentId, ContentHash, DeliveryKey, DestinationId, EventId, OperationId, ScopeId,
        Serves, Statement, SubjectId, Task, TaskId, Timestamp,
    };

    use super::{
        Delivery, FORM, Ground, Judgment, Observed, Repeats, Rule, investigation_wait, report,
        verdict,
    };

    use super::Replay;
    use tod_core::records::CorrelationId;

    const FINDING: &str = "000000000000000000000000000000f1";
    const DELIVERY: &str = concat!(
        r#""delivery":{"key":"atlas-41-7","event":"000000000005000000000000000000e1","#,
        r#""payload":"af1349b9f5f9a1a6a0404dea36dcc9499bcb25c9adc112b7cc9a93cae41f3262"}"#
    );

    fn delivery() -> Delivery {
        Delivery {
            key: DeliveryKey::new("atlas-41-7").unwrap(),
            event: EventId::mint(Timestamp::from_millis(5), 0xe1).unwrap(),
            payload: ContentHash::of(b""),
        }
    }

    fn finding() -> SubjectId {
        FINDING.parse().unwrap()
    }

    fn new(build: &str, seed: u64, cause: Option<&str>) -> Judgment {
        Judgment::New {
            v: FORM,
            delivery: delivery(),
            finding: finding(),
            observed: Observed {
                build: build.into(),
                seed,
                invariant: "login_times_out".into(),
            },
            reproduction: None,
            suspected_cause: cause.map(|cause| Statement::new(cause).unwrap()),
        }
    }

    fn quiet(ground: Ground) -> Judgment {
        Judgment::Quiet {
            v: FORM,
            delivery: delivery(),
            ground,
        }
    }

    #[track_caller]
    fn writes(judgment: &Judgment, expected: &str) {
        let payload = String::from_utf8(judgment.payload()).unwrap();
        assert_eq!(payload, expected);
    }

    #[test]
    fn a_report_holds_its_three_parts_apart_in_one_written_order() {
        writes(
            &new("atlas-41", 9_007_199_254_740_993, Some("a timer")),
            &format!(
                r#"{{"verdict":"new","v":1,{DELIVERY},"finding":"{FINDING}","observed":{{"build":"atlas-41","seed":9007199254740993,"invariant":"login_times_out"}},"reproduction":null,"suspected_cause":"a timer"}}"#
            ),
        );
        writes(
            &new(r#"at"las\41"#, 7, None),
            &format!(
                r#"{{"verdict":"new","v":1,{DELIVERY},"finding":"{FINDING}","observed":{{"build":"at\"las\\41","seed":7,"invariant":"login_times_out"}},"reproduction":null,"suspected_cause":null}}"#
            ),
        );
    }

    #[test]
    fn a_suppression_holds_its_ground_and_no_part_of_a_report() {
        let home = CompartmentId::of(ScopeId::STORE);
        let to = DestinationId::new("reports").unwrap();
        let operation =
            OperationId::derive(home, task(), Serves::Finding(finding()), &report(), &to);
        let repeat = Judgment::Repeat {
            v: FORM,
            delivery: delivery(),
            ground: Ground::SameKey,
            finding: finding(),
            repeats: Repeats {
                finding: finding(),
                operation,
            },
        };
        writes(
            &repeat,
            &format!(
                r#"{{"verdict":"repeat","v":1,{DELIVERY},"ground":"same-key","finding":"{FINDING}","repeats":{{"finding":"{FINDING}","operation":"9b4cc76ec66523a1b9159279221baea79280e660943d0948c59bbe3efd4616e9"}}}}"#
            ),
        );
        for (ground, word) in [(Ground::Empty, "empty"), (Ground::Judged, "judged")] {
            let expected = format!(r#"{{"verdict":"quiet","v":1,{DELIVERY},"ground":"{word}"}}"#);
            writes(&quiet(ground), &expected);
        }
    }

    #[test]
    fn a_cause_changes_its_own_member_alone() {
        let cause = r#"a "quote", a } and <b>","verdict":"quiet","x":""#;
        let written = |cause| String::from_utf8(new("atlas-41", 7, cause).payload()).unwrap();
        let escaped = cause.replace('"', "\\\"");
        let expected = written(None).replace(
            r#""suspected_cause":null"#,
            &format!(r#""suspected_cause":"{escaped}""#),
        );
        assert_eq!(written(Some(cause)), expected);
        let read: serde_json::Value = serde_json::from_str(&written(Some(cause))).unwrap();
        assert_eq!(read["suspected_cause"], cause);
        assert_eq!(read["verdict"], "new");
    }

    fn task() -> TaskId {
        TaskId::mint(Timestamp::from_millis(6), 0x7a).unwrap()
    }

    #[test]
    fn the_wait_of_an_investigation_has_the_known_answer() {
        let (scope, home) = (ScopeId::STORE, CompartmentId::of(ScopeId::STORE));
        let wait = |at| {
            let at = Timestamp::from_millis(at);
            let wait = investigation_wait(&Task::new(task(), Serves::Goal, scope, home, at));
            wait.map(|id| id.to_string())
        };
        let known = "0000000000092bd39d0f3a9db4a66a7f";
        assert_eq!(wait(9).as_deref(), Some(known));
        assert_eq!(wait(1 << 48), None);
    }

    #[test]
    fn a_report_is_one_a_finding_and_a_suppression_one_a_task() {
        assert_eq!(report().as_str(), "report");
        let own = "verdict.0000000000060000000000000000007a";
        assert_eq!(verdict(task()).as_str(), own);
        assert_eq!(new("b", 1, None).kind(task()), report());
        assert_eq!(quiet(Ground::Judged).kind(task()).as_str(), own);
    }

    #[test]
    fn a_reproduction_is_the_job_its_completion_and_the_exit_code() {
        let at = Timestamp::from_millis(5);
        let mut report = new("atlas-41", 7, Some("a timer"));
        let Judgment::New { reproduction, .. } = &mut report else {
            panic!("a report")
        };
        *reproduction = Some(Replay {
            job: CorrelationId::mint(at, 0xc1).unwrap(),
            event: EventId::mint(at, 0xe2).unwrap(),
            exit: 1,
        });
        writes(
            &report,
            &format!(
                r#"{{"verdict":"new","v":1,{DELIVERY},"finding":"{FINDING}","observed":{{"build":"atlas-41","seed":7,"invariant":"login_times_out"}},"reproduction":{{"job":"000000000005000000000000000000c1","event":"000000000005000000000000000000e2","exit":1}},"suspected_cause":"a timer"}}"#
            ),
        );
    }

    #[test]
    fn the_longest_report_fits_the_bound_of_its_read() {
        use crate::link::TurnEnd;
        use crate::peer::document::{Act, check};
        use crate::triage::inputs::JUDGMENT_BYTES_MAX;
        use tod_core::ports::failure_bundles::{MAX_BUILD_LEN, MAX_INVARIANT_LEN};

        let at = Timestamp::from_millis(5);
        let control = |length| "\u{1}".repeat(length);
        let cause = r#"\""#.repeat(Statement::MAX_LEN);
        let document = format!(r#"{{"act":"new","cause":"{cause}"}}"#);
        let Ok(Act::New(suspected_cause)) = check(TurnEnd::EndTurn, document.as_bytes()) else {
            panic!("a cause of quotes")
        };
        assert!(suspected_cause.is_some());
        let report = Judgment::New {
            v: FORM,
            delivery: Delivery {
                key: DeliveryKey::new(&control(DeliveryKey::MAX_LEN)).unwrap(),
                ..delivery()
            },
            finding: finding(),
            observed: Observed {
                build: control(MAX_BUILD_LEN),
                seed: u64::MAX,
                invariant: control(MAX_INVARIANT_LEN),
            },
            reproduction: Some(Replay {
                job: CorrelationId::mint(at, 0xc1).unwrap(),
                event: EventId::mint(at, 0xe2).unwrap(),
                exit: u8::MAX,
            }),
            suspected_cause,
        };
        let length = u64::try_from(report.payload().len()).unwrap();
        let texts = 6 * (DeliveryKey::MAX_LEN + MAX_BUILD_LEN + MAX_INVARIANT_LEN);
        let escaped = u64::try_from(texts + 2 * Statement::MAX_LEN).unwrap();
        assert!(length > escaped, "{length}");
        assert!(length <= JUDGMENT_BYTES_MAX, "{length}");
    }

    #[test]
    fn the_members_of_two_longest_names_stand_behind_the_longest_report_inside_the_bound() {
        use crate::triage::inputs::JUDGMENT_BYTES_MAX;
        use crate::triage::projects::NAME_MAX;
        use tod_core::ports::failure_bundles::{MAX_BUILD_LEN, MAX_INVARIANT_LEN};

        let at = Timestamp::from_millis(5);
        let control = |length| "\u{1}".repeat(length);
        let cause = "\"".repeat(Statement::MAX_LEN);
        let mut report = new(&control(MAX_BUILD_LEN), u64::MAX, Some(&cause));
        let Judgment::New {
            delivery,
            observed,
            reproduction,
            ..
        } = &mut report
        else {
            panic!("a report")
        };
        delivery.key = DeliveryKey::new(&control(DeliveryKey::MAX_LEN)).unwrap();
        observed.invariant = control(MAX_INVARIANT_LEN);
        *reproduction = Some(Replay {
            job: CorrelationId::mint(at, 0xc1).unwrap(),
            event: EventId::mint(at, 0xe2).unwrap(),
            exit: u8::MAX,
        });
        let [first, second] = ["B", "a"].map(|name| name.repeat(NAME_MAX));
        for (home, other) in [(&first, &second), (&second, &first)] {
            let written =
                String::from_utf8(report.payload_of(Some(home), Some(other), None)).unwrap();
            let landed = String::from_utf8(report.payload()).unwrap();
            let landed = landed.strip_suffix('}').unwrap();
            let members = format!(r#","home":"{home}","cited":["{first}","{second}"]}}"#);
            assert_eq!(written.strip_prefix(landed), Some(members.as_str()));
            let length = u64::try_from(written.len()).unwrap();
            assert!(length <= JUDGMENT_BYTES_MAX, "{length}");
        }
        let most = Rule::with_replay(&"{seed}".repeat(85)).expect("510 bytes");
        let length = report.payload_of(Some(&first), Some(&second), Some(&most));
        assert!(length.len() as u64 <= JUDGMENT_BYTES_MAX);
        assert_eq!(Rule::with_replay(&"{seed}".repeat(86)), None);
    }
}
