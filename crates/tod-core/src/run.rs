//! The runner port carries a run's requests to the host and the host's replies back to the run. One frame's
//! body holds one value in its `postcard` form, at most `MAX_FRAME_BODY_LEN` bytes.
//!
//! The wire form writes a variant as its number in declaration order, so a later variant stands at the end of
//! its enum. The host binds the lease, the token, the task and the run from the run it supervises, so a request
//! carries the call's own values alone.

use serde::{Deserialize, Serialize};

use crate::ports::record_store::{Record, RecordKind};
use crate::records::{self, CorrelationId, Key, OperationId, OperationState, WaitState};
use crate::verbs::{EffectRequest, Question, Step, ToolRequest, WaitRequest, WakeContext};

/// `MAX_FRAME_BODY_LEN` limits the byte length of one complete `postcard`-encoded value.
pub const MAX_FRAME_BODY_LEN: usize = records::MAX_BODY_LEN;

/// The host returns the reply specified for the request's variant, or `RunReply::Refused`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum RunRequest {
    /// The host replies with `RunReply::WakeContext`.
    WakeContext,
    /// The host replies with `RunReply::Record`.
    Read(Key),
    /// The host replies with `RunReply::Stepped`.
    CommitStep(Step),
    /// The host replies with `RunReply::Wait`, the wait's stored state.
    RegisterWait(WaitRequest),
    /// The host replies with `RunReply::Effect`, the operation's id and stored state.
    RequestEffect(EffectRequest),
    /// The host replies with `RunReply::Correlation`, the minted id.
    RunTool(ToolRequest),
    /// The host replies with `RunReply::Correlation`, the minted id.
    AskPerson(Question),
    /// The host returns the model output's bytes in `RunReply::Model`.
    ModelCall(Vec<u8>),
    /// The host replies with `RunReply::JobLog`: at most `max` bytes of the log of `job` from offset `from`.
    JobRead {
        job: CorrelationId,
        from: u64,
        max: u32,
    },
}

/// The relay pairs a reply's kind with its request; the port carries any reply for any request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum RunReply {
    WakeContext(WakeContext),
    /// The wire form pairs the record's kind code with the bytes of `records::encode`.
    Record(#[serde(with = "record_form")] Record),
    Stepped,
    Wait(WaitState),
    /// The operation's stored state may be `Unknown`.
    Effect(OperationId, OperationState),
    Correlation(CorrelationId),
    Model(Vec<u8>),
    /// `next` is the offset where the following read starts.
    JobLog {
        bytes: Vec<u8>,
        next: u64,
    },
    Refused(RunRefusal),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum RunRefusal {
    /// The gate or the cap denied the call.
    Denied,
    /// The request names a wait, a job or an event of another task.
    WrongTask,
    /// Contention stopped the call before it committed.
    Busy,
    /// The call may have committed.
    OutcomeUnknown,
    /// The task's wait rule refused the call.
    Quiet,
    /// The wake context's rows would pass `MAX_FRAME_BODY_LEN` bytes.
    TooLarge,
    Invalid,
}

/// Adding a kind to `RecordKind::ALL` makes its code available to `kind_of`.
fn kind_of(code: u8) -> Option<RecordKind> {
    RecordKind::ALL.into_iter().find(|kind| kind.code() == code)
}

/// The wire format pairs the record's kind code with its stored body. Deserialization rejects unknown kind
/// codes and bodies that `records::decode` rejects. Serialization fails if `records::encode` fails.
mod record_form {
    use serde::de::Error as _;
    use serde::ser::Error as _;
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    use super::kind_of;
    use crate::ports::record_store::Record;
    use crate::records;

    pub(super) fn serialize<S: Serializer>(
        record: &Record,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        let body = records::encode(record).map_err(S::Error::custom)?;
        (record.kind().code(), body).serialize(serializer)
    }

    pub(super) fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Record, D::Error> {
        let (code, body) = <(u8, Vec<u8>)>::deserialize(deserializer)?;
        let kind = kind_of(code).ok_or_else(|| D::Error::custom("no record kind has this code"))?;
        records::decode(kind, &body).map_err(D::Error::custom)
    }
}

#[cfg(test)]
mod tests {
    use super::{RunRefusal, RunReply, RunRequest, kind_of};
    use crate::ports::record_store::{Record, RecordKind};
    use crate::records::{
        CancelRule, CompartmentId, CorrelationId, DestinationId, EffectKind, EventId, GoalVersion,
        Key, OperationId, OperationState, ScopeId, Serves, Statement, Task, TaskId, Timestamp,
        Trigger, WaitState, encode,
    };
    use crate::verbs::{
        EffectRequest, Question, Step, StepEnd, ToolRequest, WaitRequest, WakeContext,
    };

    fn at(millis: u64) -> Timestamp {
        Timestamp::from_millis(millis)
    }

    fn task() -> Task {
        let scope = ScopeId::mint(at(1), 1).expect("a time inside the id range");
        let id = TaskId::mint(at(2), 2).expect("a time inside the id range");
        Task::new(id, Serves::Goal, scope, CompartmentId::of(scope), at(3))
    }

    fn correlation(draw: u128) -> CorrelationId {
        CorrelationId::mint(at(4), draw).expect("a time inside the id range")
    }

    fn effect() -> EffectRequest {
        let kind = EffectKind::new("send").expect("a label");
        let destination = DestinationId::new("mail").expect("a text");
        EffectRequest::new(kind, destination, vec![0, 255])
    }

    fn requests() -> Vec<RunRequest> {
        let event = EventId::mint(at(5), 5).expect("a time inside the id range");
        let wait = WaitRequest::new(
            correlation(1),
            Trigger::CompletionEvent,
            at(9),
            CancelRule::WithTask,
        );
        let step = Step::new(
            vec![event],
            vec![wait.clone()],
            vec![effect()],
            StepEnd::Park,
        );
        vec![
            RunRequest::WakeContext,
            RunRequest::Read(Key::Task(task().id)),
            RunRequest::CommitStep(step),
            RunRequest::RegisterWait(wait),
            RunRequest::RequestEffect(effect()),
            RunRequest::RunTool(ToolRequest::new(vec![1, 2, 3])),
            RunRequest::AskPerson(Question::new(Statement::new("why?").expect("a text"))),
            RunRequest::ModelCall(vec![7; 40]),
            RunRequest::JobRead {
                job: correlation(2),
                from: 300,
                max: 4096,
            },
        ]
    }

    const REFUSALS: [RunRefusal; 7] = [
        RunRefusal::Denied,
        RunRefusal::WrongTask,
        RunRefusal::Busy,
        RunRefusal::OutcomeUnknown,
        RunRefusal::Quiet,
        RunRefusal::TooLarge,
        RunRefusal::Invalid,
    ];

    fn replies() -> Vec<RunReply> {
        let task = task();
        let event = EventId::mint(at(6), 6).expect("a time inside the id range");
        let goals = vec![GoalVersion::new(2).expect("a version")];
        let context = WakeContext::new(task.clone(), goals, Vec::new(), Vec::new(), vec![event]);
        let (kind, destination) = (effect().kind, effect().destination);
        let operation =
            OperationId::derive(task.compartment, task.id, task.serves, &kind, &destination);
        let mut replies = vec![
            RunReply::WakeContext(context),
            RunReply::Record(Record::Task(task)),
            RunReply::Stepped,
            RunReply::Wait(WaitState::Open),
            RunReply::Effect(operation, OperationState::Unknown),
            RunReply::Correlation(correlation(3)),
            RunReply::Model(vec![9; 33]),
            RunReply::JobLog {
                bytes: b"log line\n".to_vec(),
                next: 309,
            },
        ];
        replies.extend(REFUSALS.map(RunReply::Refused));
        replies
    }

    /// Checks that `value` decodes to itself, encodes twice to equal bytes and opens with the variant's
    /// number `tag`.
    fn round_trips<T>(tag: usize, value: &T)
    where
        T: serde::Serialize + serde::de::DeserializeOwned + PartialEq + std::fmt::Debug,
    {
        let bytes = postcard::to_allocvec(value).expect("the value encodes");
        assert_eq!(
            postcard::to_allocvec(value).expect("the value encodes"),
            bytes,
            "{value:?} encodes to equal bytes twice"
        );
        assert_eq!(
            usize::from(bytes[0]),
            tag,
            "{value:?} opens with its variant's number"
        );
        let decoded: T = postcard::from_bytes(&bytes).expect("the bytes decode");
        assert_eq!(&decoded, value, "{value:?} decodes to itself");
    }

    #[test]
    fn every_request_reply_and_refusal_round_trips() {
        let requests = requests();
        assert_eq!(requests.len(), 9, "one value of each request kind");
        requests
            .iter()
            .enumerate()
            .for_each(|(tag, value)| round_trips(tag, value));
        let replies = replies();
        assert_eq!(
            replies.len(),
            15,
            "one value of each reply kind and refusal"
        );
        for (at, value) in replies.iter().enumerate() {
            round_trips(at.min(8), value);
        }
        REFUSALS
            .iter()
            .enumerate()
            .for_each(|(tag, value)| round_trips(tag, value));
    }

    /// The bytes of a `RunReply::Record`: the variant's number 1, then the pair of `code` and `body`.
    fn record_reply_bytes(code: u8, body: &[u8]) -> Vec<u8> {
        let pair = postcard::to_allocvec(&(code, body)).expect("the pair encodes");
        [&[1], &pair[..]].concat()
    }

    #[test]
    fn a_record_crosses_as_its_kind_code_and_stored_body() {
        let record = Record::Task(task());
        let body = encode(&record).expect("the record encodes");
        let len = u8::try_from(body.len()).expect("a short body");
        assert!(len < 0x80, "the length takes one varint byte");
        let bytes = postcard::to_allocvec(&RunReply::Record(record.clone())).expect("encodes");
        let code = RecordKind::Task.code();
        assert_eq!(bytes, [&[1, code, len][..], &body].concat());
        assert_eq!(bytes, record_reply_bytes(code, &body));

        let unknown = record_reply_bytes(0xEE, &body);
        assert_eq!(
            postcard::from_bytes::<RunReply>(&unknown),
            Err(postcard::Error::SerdeDeCustom),
            "no kind has code 0xEE"
        );
        let mut padded = body.clone();
        padded.push(0);
        assert_eq!(
            postcard::from_bytes::<RunReply>(&record_reply_bytes(code, &padded)),
            Err(postcard::Error::SerdeDeCustom),
            "a stored body with one byte added fails the decode"
        );
    }

    #[test]
    fn the_kind_map_returns_each_kind_for_its_code() {
        for kind in RecordKind::ALL {
            assert_eq!(kind_of(kind.code()), Some(kind), "{kind:?}");
        }
        assert_eq!(kind_of(0), None, "no kind has code 0");
    }

    #[test]
    fn a_question_over_its_bound_fails_the_decode() {
        let long = "q".repeat(Statement::MAX_LEN + 1);
        let bytes = postcard::to_allocvec(&long).expect("a string encodes");
        assert_eq!(
            postcard::from_bytes::<Question>(&bytes),
            Err(postcard::Error::SerdeDeCustom)
        );
        let longest = "q".repeat(Statement::MAX_LEN);
        let bytes = postcard::to_allocvec(&longest).expect("a string encodes");
        let question = postcard::from_bytes::<Question>(&bytes).expect("the longest text decodes");
        assert_eq!(question.text.as_str().len(), Statement::MAX_LEN);
    }
}
