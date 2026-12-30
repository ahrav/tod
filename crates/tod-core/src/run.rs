//! The runner port carries a run's requests to the host and the host's replies back to the run. One frame's
//! body holds one value in its `postcard` form, at most `MAX_FRAME_BODY_LEN` bytes.
//!
//! The wire form writes a variant as its number in declaration order, so a later variant stands at the end of
//! its enum. The host binds the lease, the token, the task and the run from the run it supervises, so a request
//! carries the call's own values alone.

use postcard::ser_flavors::Flavor;
use serde::{Deserialize, Serialize};

use crate::ports::model_access::ModelRecovery;
use crate::ports::record_store::{Record, RecordKind};
use crate::ports::sandbox::Presence;
use crate::records::{self, CorrelationId, Key, OperationId, OperationState, WaitState};
use crate::verbs::{EffectRequest, Question, Step, ToolRequest, WaitRequest, WakeContext};

/// `RECORD_REPLY_ENVELOPE_LEN` bounds the bytes that `postcard` writes beside the stored body of a
/// `RunReply::Record`:
///
/// - `postcard` encodes the variant's number in one byte because every reply variant's number is below 128.
/// - The record's kind code is a `u8`, one byte.
/// - `postcard` uses at most three bytes for the body's length because `records::MAX_BODY_LEN` fits in 21 bits.
///
/// Increase `RECORD_REPLY_ENVELOPE_LEN` to six if the `RunReply::Record` variant number reaches 128.
pub const RECORD_REPLY_ENVELOPE_LEN: usize = 5;

/// `MAX_FRAME_BODY_LEN` limits the byte length of one complete `postcard`-encoded value. A record whose body
/// holds at most `records::MAX_BODY_LEN` bytes fits in one frame as a `RunReply::Record`.
pub const MAX_FRAME_BODY_LEN: usize = records::MAX_BODY_LEN + RECORD_REPLY_ENVELOPE_LEN;

/// `MAX_RESULT_STORED_LEN` bounds the stored bytes of one job read, so its `RunReply::JobLog` fits one frame. A
/// stored byte renders to at most four bytes, and 90 bytes cover the tool result's header (60 bytes) and footer
/// (16 bytes) and the reply's envelope (14 bytes).
pub const MAX_RESULT_STORED_LEN: usize = (MAX_FRAME_BODY_LEN - 90) / 4;

/// `MAX_ROW_KEYS` bounds the keys of one `RunReply::RowKeys`, and with them the rows that the host reads for
/// one page. The widest key of a page, an operation's, encodes to 33 bytes, so a full page encodes to at most
/// 135,172 bytes, inside one frame.
pub const MAX_ROW_KEYS: usize = 4096;

/// The header line is `<tool_result source="job <id>">`, where `<id>` is the 32 lowercase hexadecimal digits
/// of `job`. The body encodes `<` as `&lt;` and `>` as `&gt;` and copies every other byte, `&` and non-UTF-8
/// bytes included, so the stored inputs `<` and `&lt;` both render as `&lt;`. A line feed separates the body
/// from the footer line `</tool_result>`. Empty input renders the header and the footer. For inputs up to
/// `MAX_RESULT_STORED_LEN` stored bytes, the rendered result fits in one `RunReply::JobLog` frame.
#[must_use]
pub fn render_tool_result(job: CorrelationId, stored: &[u8]) -> Vec<u8> {
    const FOOTER: &[u8] = b"\n</tool_result>\n";
    let mut result = format!("<tool_result source=\"job {job}\">\n").into_bytes();
    result.reserve(stored.len() + FOOTER.len());
    for &byte in stored {
        match byte {
            b'<' => result.extend_from_slice(b"&lt;"),
            b'>' => result.extend_from_slice(b"&gt;"),
            other => result.push(other),
        }
    }
    result.extend_from_slice(FOOTER);
    result
}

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
    /// The bytes the peer appends to its conversation. The host builds the full prompt from the run's earlier
    /// context, its policy and these bytes, and returns the model output's bytes in `RunReply::Model`.
    ModelCall(#[serde(with = "body_form")] Vec<u8>),
    /// The host replies with `RunReply::JobLog`: the tool result of at most `max` stored bytes of the log of `job`
    /// from offset `from`, with `max` cut to `MAX_RESULT_STORED_LEN`. `from` and `max` count stored bytes.
    /// Where `max` is 0 the host replies with `RunReply::Presence`, the job's probe.
    JobRead {
        job: CorrelationId,
        from: u64,
        max: u32,
    },
    /// The host replies with `RunReply::RowKeys`, the next page of the keys of the task's rows. `after` is
    /// `None` for the first page and the last key of the page before for each later one. The host replies
    /// `Invalid` for an `after` that no page lists: a key of another kind, or another task's key.
    RowKeys { after: Option<Key> },
    /// The payload contains the body of one provider request. The host returns the provider's answer in
    /// `RunReply::Model`.
    ProviderCall(#[serde(with = "body_form")] Vec<u8>),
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
    Model(#[serde(with = "body_form")] Vec<u8>),
    /// `bytes` contains the output of `render_tool_result` for this read, so it always holds the tool result's
    /// header and footer, and one stored byte renders to up to four bytes. `next` is the stored offset where the
    /// following read starts. A run detects new output when `next` exceeds the read's `from`. A running job can
    /// append output after a read returns `next == from`.
    JobLog {
        #[serde(with = "body_form")]
        bytes: Vec<u8>,
        next: u64,
    },
    Refused(RunRefusal),
    /// The probe of a job, the reply to a `RunRequest::JobRead` whose `max` is 0.
    Presence(Presence),
    /// One page of the keys of the rows that a wake context of the run's task holds: the task's key, then the
    /// keys of its operations, of its waits and of its pending events, each kind in key order. A page holds at
    /// most `MAX_ROW_KEYS` keys, and `more` is true where a key stands behind its last. The run reads the row
    /// of a key by `RunRequest::Read`.
    RowKeys {
        keys: Vec<Key>,
        more: bool,
    },
}

impl RunReply {
    /// `true` where the reply's `postcard` form, the body of its frame, is at most `MAX_FRAME_BODY_LEN` bytes.
    /// `fits_one_frame` returns `false` if serialization fails.
    #[must_use]
    pub fn fits_one_frame(&self) -> bool {
        postcard::serialize_with_flavor(self, FrameRoom(MAX_FRAME_BODY_LEN)).is_ok()
    }
}

/// `FrameRoom` tracks the remaining frame-body capacity and rejects an entire write if its length exceeds that
/// capacity.
struct FrameRoom(usize);

impl Flavor for FrameRoom {
    type Output = ();

    fn try_push(&mut self, byte: u8) -> postcard::Result<()> {
        self.try_extend(&[byte])
    }

    fn try_extend(&mut self, bytes: &[u8]) -> postcard::Result<()> {
        let left = self.0.checked_sub(bytes.len());
        self.0 = left.ok_or(postcard::Error::SerializeBufferFull)?;
        Ok(())
    }

    fn finalize(self) -> postcard::Result<()> {
        Ok(())
    }
}

/// Why the host refused a request. A refusal is a tag that holds no text, so a run learns the class of the
/// refusal and its retry rule from the tag; `Recover` adds the recovery that the model path named.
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
    /// The run's own read-and-plan rule refused the call: a wait that this run stored stands `Open`, and the
    /// run's wait budget refused the model call, or its budgeted model call holds effects, tool calls, questions
    /// and steps with an effect until none of its waits is `Open`.
    Quiet,
    /// The wake context's rows would pass `MAX_FRAME_BODY_LEN` bytes. Only a wake context takes this tag. The
    /// run pages the keys of those rows by `RunRequest::RowKeys`.
    /// The relay's `context` also answers this tag where the wake context's rows fit and
    /// `RunReply::fits_one_frame` returns `false`: the encoded reply exceeds `MAX_FRAME_BODY_LEN` bytes or
    /// serialization fails.
    TooLarge,
    /// Every refusal that no other tag names.
    Invalid,
    /// The model call faulted, and the recovery permits a new call, which is a new turn.
    Recover(ModelRecovery),
}

/// Adding a kind to `RecordKind::ALL` makes its code available to `kind_of`.
fn kind_of(code: u8) -> Option<RecordKind> {
    RecordKind::ALL.into_iter().find(|kind| kind.code() == code)
}

/// On decode, `body_form` copies the borrowed slice once into the result. `postcard` preserves the `Vec<u8>` wire
/// format: a varint length followed by the body bytes.
mod body_form {
    use serde::{Deserialize, Deserializer, Serializer};

    pub(super) fn serialize<S: Serializer>(body: &[u8], serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_bytes(body)
    }

    /// The deserializer must lend the body bytes.
    pub(super) fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Vec<u8>, D::Error> {
        <&[u8]>::deserialize(deserializer).map(<[u8]>::to_vec)
    }
}

/// The wire format pairs the record's kind code with its stored body. Deserialization rejects unknown kind
/// codes and bodies that `records::decode` rejects. Serialization fails if `records::encode` fails.
mod record_form {
    use serde::de::Error as _;
    use serde::ser::Error as _;
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    use super::{body_form, kind_of};
    use crate::ports::record_store::Record;
    use crate::records;

    #[derive(Serialize)]
    struct Stored(
        u8,
        #[serde(serialize_with = "body_form::serialize")] Vec<u8>,
    );

    pub(super) fn serialize<S: Serializer>(
        record: &Record,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        let body = records::encode(record).map_err(S::Error::custom)?;
        Stored(record.kind().code(), body).serialize(serializer)
    }

    pub(super) fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Record, D::Error> {
        let (code, body) = <(u8, &[u8])>::deserialize(deserializer)?;
        let kind = kind_of(code).ok_or_else(|| D::Error::custom("no record kind has this code"))?;
        records::decode(kind, body).map_err(D::Error::custom)
    }
}

#[cfg(test)]
mod tests {
    use super::{
        Flavor, FrameRoom, MAX_FRAME_BODY_LEN, MAX_RESULT_STORED_LEN, MAX_ROW_KEYS,
        RECORD_REPLY_ENVELOPE_LEN, RunRefusal, RunReply, RunRequest, kind_of, render_tool_result,
    };
    use crate::ports::model_access::ModelRecovery;
    use crate::ports::record_store::{Record, RecordKind};
    use crate::ports::sandbox::Presence;
    use crate::records::{
        CancelRule, CompartmentId, ContentHash, CorrelationId, DestinationId, EffectKind, EventId,
        FormError, GoalVersion, Key, MAX_BODY_LEN, Note, NoteId, Operation, OperationId,
        OperationState, SchemaVersion, ScopeId, Serves, SourceId, Statement, SubjectId, Task,
        TaskId, Timestamp, Trigger, Wait, WaitState, decode, encode,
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
            RunRequest::RowKeys {
                after: Some(Key::Wait(correlation(5))),
            },
            RunRequest::ProviderCall(vec![7; 3]),
        ]
    }

    const REFUSALS: [RunRefusal; 11] = [
        RunRefusal::Denied,
        RunRefusal::WrongTask,
        RunRefusal::Busy,
        RunRefusal::OutcomeUnknown,
        RunRefusal::Quiet,
        RunRefusal::TooLarge,
        RunRefusal::Invalid,
        RunRefusal::Recover(ModelRecovery::BackOff),
        RunRefusal::Recover(ModelRecovery::Compact),
        RunRefusal::Recover(ModelRecovery::Retry),
        RunRefusal::Recover(ModelRecovery::Stop),
    ];

    /// One reply of each kind but `Refused`, which the refusal loop wraps around each refusal.
    fn replies() -> Vec<RunReply> {
        let task = task();
        let event = EventId::mint(at(6), 6).expect("a time inside the id range");
        let goals = vec![GoalVersion::new(2).expect("a version")];
        let (kind, destination) = (effect().kind, effect().destination);
        let operation =
            OperationId::derive(task.compartment, task.id, task.serves, &kind, &destination);
        let mut row = Operation::new(
            operation,
            task.id,
            ContentHash::of(&[0, 255]),
            destination.clone(),
            task.scope,
            task.compartment,
            at(7),
        );
        row.state = OperationState::Unknown;
        let wait = Wait::new(
            correlation(4),
            task.id,
            Trigger::CompletionEvent,
            at(9),
            CancelRule::WithTask,
            task.scope,
            task.compartment,
            at(8),
        );
        let context = WakeContext::new(task.clone(), goals, vec![row], vec![wait], vec![event]);
        let keys = vec![Key::Task(task.id), Key::Operation(operation)];
        vec![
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
            RunReply::Presence(Presence::Live),
            RunReply::RowKeys { keys, more: true },
        ]
    }

    /// Each request's variant number, one arm for each variant, so that a new variant needs its own number.
    fn request_tag(request: &RunRequest) -> u8 {
        match request {
            RunRequest::WakeContext => 0,
            RunRequest::Read(_) => 1,
            RunRequest::CommitStep(_) => 2,
            RunRequest::RegisterWait(_) => 3,
            RunRequest::RequestEffect(_) => 4,
            RunRequest::RunTool(_) => 5,
            RunRequest::AskPerson(_) => 6,
            RunRequest::ModelCall(_) => 7,
            RunRequest::JobRead { .. } => 8,
            RunRequest::RowKeys { .. } => 9,
            RunRequest::ProviderCall(_) => 10,
        }
    }

    /// Each reply's variant number, one arm for each variant.
    fn reply_tag(reply: &RunReply) -> u8 {
        match reply {
            RunReply::WakeContext(_) => 0,
            RunReply::Record(_) => 1,
            RunReply::Stepped => 2,
            RunReply::Wait(_) => 3,
            RunReply::Effect(..) => 4,
            RunReply::Correlation(_) => 5,
            RunReply::Model(_) => 6,
            RunReply::JobLog { .. } => 7,
            RunReply::Refused(_) => 8,
            RunReply::Presence(_) => 9,
            RunReply::RowKeys { .. } => 10,
        }
    }

    /// Each refusal's variant number, one arm for each variant.
    fn refusal_tag(refusal: RunRefusal) -> u8 {
        match refusal {
            RunRefusal::Denied => 0,
            RunRefusal::WrongTask => 1,
            RunRefusal::Busy => 2,
            RunRefusal::OutcomeUnknown => 3,
            RunRefusal::Quiet => 4,
            RunRefusal::TooLarge => 5,
            RunRefusal::Invalid => 6,
            RunRefusal::Recover(_) => 7,
        }
    }

    /// Checks that `value` decodes to itself, encodes twice to equal bytes and opens with the variant's
    /// number `tag`.
    fn round_trips<T>(tag: u8, value: &T)
    where
        T: serde::Serialize + serde::de::DeserializeOwned + PartialEq + std::fmt::Debug,
    {
        let bytes = postcard::to_allocvec(value).expect("the value encodes");
        assert_eq!(
            postcard::to_allocvec(value).expect("the value encodes"),
            bytes,
            "{value:?} encodes to equal bytes twice"
        );
        assert_eq!(bytes[0], tag, "{value:?} opens with its variant's number");
        let decoded: T = postcard::from_bytes(&bytes).expect("the bytes decode");
        assert_eq!(&decoded, value, "{value:?} decodes to itself");
    }

    #[test]
    fn every_request_reply_and_refusal_round_trips() {
        let requests = requests();
        assert_eq!(requests.len(), 11, "one value of each request kind");
        for request in &requests {
            round_trips(request_tag(request), request);
        }
        let replies = replies();
        assert_eq!(
            replies.len(),
            10,
            "one value of each reply kind but Refused"
        );
        for reply in &replies {
            round_trips(reply_tag(reply), reply);
        }
        for refusal in REFUSALS {
            round_trips(refusal_tag(refusal), &refusal);
            let reply = RunReply::Refused(refusal);
            round_trips(reply_tag(&reply), &reply);
        }
    }

    /// The number one past the last variant of `T`, the first that the decoder refuses as no variant.
    fn variant_count<T: serde::de::DeserializeOwned>() -> usize {
        (0..=usize::from(u8::MAX))
            .find(|number| {
                let bytes = postcard::to_allocvec(number).expect("a number encodes");
                postcard::from_bytes::<T>(&bytes)
                    .is_err_and(|e| e == postcard::Error::SerdeDeCustom)
            })
            .expect("a number up to 255 names no variant")
    }

    #[test]
    fn presence_decodes_to_itself_and_keeps_its_number() {
        for (presence, number) in [
            (Presence::Unknown, 0),
            (Presence::Gone, 1),
            (Presence::Live, 2),
        ] {
            pinned(&RunReply::Presence(presence), &[9, number]);
        }
        assert_eq!(
            variant_count::<RunReply>(),
            11,
            "Presence stands last but one, before RowKeys"
        );
    }

    /// The 17 bytes of a task's, a wait's or an event's key whose id is `id`, behind its variant's number.
    fn key_bytes(number: u8, id: [u8; 16]) -> Vec<u8> {
        [&[number][..], &id].concat()
    }

    #[test]
    fn row_keys_decode_to_themselves_and_stand_last() {
        pinned(&RunRequest::RowKeys { after: None }, &[9, 0]);
        let wait = correlation(5);
        let after = Some(Key::Wait(wait));
        let wait = key_bytes(3, wait.to_bytes());
        pinned(
            &RunRequest::RowKeys { after },
            &[&[9, 1][..], &wait].concat(),
        );
        pinned(&RunRequest::ProviderCall(vec![7; 3]), &[10, 3, 7, 7, 7]);
        assert_eq!(
            variant_count::<RunRequest>(),
            11,
            "ProviderCall stands last among the requests, behind RowKeys"
        );
        let none = RunReply::RowKeys {
            keys: vec![],
            more: false,
        };
        pinned(&none, &[10, 0, 0]);
        let task = task().id;
        let page = RunReply::RowKeys {
            keys: vec![Key::Task(task), Key::Wait(correlation(5))],
            more: true,
        };
        let task = key_bytes(2, task.to_bytes());
        pinned(&page, &[&[10, 2][..], &task, &wait, &[1]].concat());
        assert_eq!(
            variant_count::<RunReply>(),
            11,
            "RowKeys stands last among the replies"
        );
    }

    #[test]
    fn the_fullest_page_of_row_keys_fits_one_frame() {
        let (task, event) = (
            task(),
            EventId::mint(at(6), 6).expect("a time inside the id range"),
        );
        let (kind, destination) = (effect().kind, effect().destination);
        let operation =
            OperationId::derive(task.compartment, task.id, task.serves, &kind, &destination);
        let listed = [
            (Key::Task(task.id), 17),
            (Key::Operation(operation), 33),
            (Key::Wait(correlation(5)), 17),
            (Key::Event(event), 17),
        ];
        for (key, len) in &listed {
            let bytes = postcard::to_allocvec(key).expect("a key encodes");
            assert_eq!(bytes.len(), *len, "{key:?}");
        }
        let widest = RunReply::RowKeys {
            keys: vec![Key::Operation(operation); MAX_ROW_KEYS],
            more: true,
        };
        let bytes = postcard::to_allocvec(&widest).expect("the reply encodes");
        assert_eq!(bytes.len(), 1 + 2 + 33 * MAX_ROW_KEYS + 1);
        assert_eq!(bytes.len(), 135_172);
        assert!(fits_a_frame(&bytes), "the fullest page fits one frame");
        assert_eq!(
            postcard::from_bytes::<RunReply>(&bytes),
            Ok(widest),
            "the reader decodes the fullest page"
        );
    }

    #[test]
    fn recover_decodes_to_itself_and_stands_last() {
        for (recovery, number) in [
            (ModelRecovery::BackOff, 0),
            (ModelRecovery::Compact, 1),
            (ModelRecovery::Retry, 2),
            (ModelRecovery::Stop, 3),
        ] {
            pinned(&RunRefusal::Recover(recovery), &[7, number]);
            pinned(
                &RunReply::Refused(RunRefusal::Recover(recovery)),
                &[8, 7, number],
            );
        }
        assert_eq!(
            variant_count::<RunRefusal>(),
            8,
            "Recover stands last among the refusals"
        );
    }

    /// Checks that `value` encodes to `bytes` and that `bytes` decode to `value`.
    fn pinned<T>(value: &T, bytes: &[u8])
    where
        T: serde::Serialize + serde::de::DeserializeOwned + PartialEq + std::fmt::Debug,
    {
        assert_eq!(
            postcard::to_allocvec(value).expect("the value encodes"),
            bytes,
            "{value:?} encodes to its pinned bytes"
        );
        assert_eq!(
            &postcard::from_bytes::<T>(bytes).expect("the pinned bytes decode"),
            value,
            "the pinned bytes decode to {value:?}"
        );
    }

    #[test]
    fn the_wire_bytes_stay_pinned() {
        let ends = [
            (StepEnd::Continue, 0),
            (StepEnd::Park, 1),
            (StepEnd::Finish, 2),
        ];
        for (then, tag) in ends {
            let step = Step::new(Vec::new(), Vec::new(), Vec::new(), then);
            pinned(&RunRequest::CommitStep(step), &[2, 0, 0, 0, tag]);
        }
        let read = RunRequest::JobRead {
            job: correlation(2),
            from: 300,
            max: 4096,
        };
        let job = [0, 0, 0, 0, 0, 4, 0, 0, 0, 0, 0, 0, 0, 0, 0, 2];
        pinned(&read, &[&[8][..], &job, &[0xAC, 0x02, 0x80, 0x20]].concat());
        let log = RunReply::JobLog {
            bytes: b"ab".to_vec(),
            next: 300,
        };
        pinned(&log, &[7, 2, b'a', b'b', 0xAC, 0x02]);
        pinned(&RunReply::Refused(RunRefusal::Invalid), &[8, 6]);
    }

    /// These cases cover both sides of each varint width transition below the frame limit. The largest body leaves
    /// four bytes for the tag and length prefix.
    const BODY_LENGTHS: [(usize, &[u8]); 7] = [
        (0, &[0x00]),
        (1, &[0x01]),
        (127, &[0x7F]),
        (128, &[0x80, 0x01]),
        (16_383, &[0xFF, 0x7F]),
        (16_384, &[0x80, 0x80, 0x01]),
        (MAX_FRAME_BODY_LEN - 4, &[0x81, 0x80, 0x40]),
    ];

    #[test]
    fn a_body_crosses_as_its_length_and_its_bytes() {
        for (len, varint) in BODY_LENGTHS {
            let body: Vec<u8> = (0..=250).cycle().take(len).collect();
            let wire = |tag: u8| [&[tag], varint, &body[..]].concat();
            pinned(&RunRequest::ModelCall(body.clone()), &wire(7));
            pinned(&RunRequest::ProviderCall(body.clone()), &wire(10));
            pinned(&RunReply::Model(body.clone()), &wire(6));
            let log = RunReply::JobLog {
                bytes: body.clone(),
                next: 300,
            };
            pinned(&log, &[&wire(7)[..], &[0xAC, 0x02]].concat());
            for tag in [7, 10] {
                let cut = wire(tag);
                assert_eq!(
                    postcard::from_bytes::<RunRequest>(&cut[..cut.len() - 1]),
                    Err(postcard::Error::DeserializeUnexpectedEnd),
                    "request {tag} of {len} bytes without its last byte"
                );
            }
        }
    }

    struct Writes(Vec<usize>);

    impl Flavor for Writes {
        type Output = Vec<usize>;

        fn try_push(&mut self, byte: u8) -> postcard::Result<()> {
            self.try_extend(&[byte])
        }

        fn try_extend(&mut self, bytes: &[u8]) -> postcard::Result<()> {
            self.0.push(bytes.len());
            Ok(())
        }

        fn finalize(self) -> postcard::Result<Vec<usize>> {
            Ok(self.0)
        }
    }

    #[test]
    fn a_body_past_the_frame_bound_is_refused_as_one_write() {
        let over = MAX_FRAME_BODY_LEN - 3;
        for request in [RunRequest::ModelCall, RunRequest::ProviderCall] {
            let request = request(vec![0; over]);
            let writes = postcard::serialize_with_flavor(&request, Writes(vec![]));
            assert_eq!(
                writes.expect("the request encodes").last(),
                Some(&over),
                "the encoder hands the whole body to one write"
            );
            assert_eq!(
                postcard::serialize_with_flavor(&request, FrameRoom(MAX_FRAME_BODY_LEN)),
                Err(postcard::Error::SerializeBufferFull)
            );
        }
        assert!(!RunReply::Model(vec![0; over]).fits_one_frame());
    }

    #[test]
    fn a_reply_s_body_reaches_the_encoder_as_one_write() {
        let len = 70_000;
        let record = Record::Task(task());
        let stored = encode(&record).expect("the record encodes").len();
        let log = RunReply::JobLog {
            bytes: vec![7; len],
            next: 300,
        };
        let replies = [
            (RunReply::Model(vec![7; len]), len),
            (log, len),
            (RunReply::Record(record), stored),
        ];
        for (reply, len) in replies {
            let writes = postcard::serialize_with_flavor(&reply, Writes(vec![]));
            let writes = writes.expect("the reply encodes");
            let whole = writes.contains(&len);
            assert!(whole, "{len} bytes in {} writes", writes.len());
        }
    }

    struct Reads<'de> {
        rest: &'de [u8],
        taken: Vec<usize>,
    }

    impl<'de> postcard::de_flavors::Flavor<'de> for Reads<'de> {
        type Remainder = Vec<usize>;
        type Source = &'de [u8];

        fn pop(&mut self) -> postcard::Result<u8> {
            self.try_take_n(1).map(|bytes| bytes[0])
        }

        fn try_take_n(&mut self, count: usize) -> postcard::Result<&'de [u8]> {
            let end = postcard::Error::DeserializeUnexpectedEnd;
            let (bytes, rest) = self.rest.split_at_checked(count).ok_or(end)?;
            self.rest = rest;
            self.taken.push(count);
            Ok(bytes)
        }

        fn finalize(self) -> postcard::Result<Vec<usize>> {
            Ok(self.taken)
        }
    }

    fn reads<'de, T: serde::Deserialize<'de>>(frame: &'de [u8]) -> Vec<usize> {
        let reads = Reads {
            rest: frame,
            taken: vec![],
        };
        let mut decoder = postcard::Deserializer::from_flavor(reads);
        T::deserialize(&mut decoder).expect("the frame decodes");
        decoder.finalize().expect("the reads are counted")
    }

    #[test]
    fn a_body_leaves_the_decoder_as_one_read() {
        let len = 70_000;
        for request in [RunRequest::ModelCall, RunRequest::ProviderCall] {
            let request = request(vec![7; len]);
            let frame = postcard::to_allocvec(&request).expect("the request encodes");
            assert!(reads::<RunRequest>(&frame).contains(&len), "{:?}", frame[0]);
        }
        let record = Record::Task(task());
        let stored = encode(&record).expect("the record encodes").len();
        let log = RunReply::JobLog {
            bytes: vec![7; len],
            next: 300,
        };
        let replies = [
            (RunReply::Model(vec![7; len]), len),
            (log, len),
            (RunReply::Record(record), stored),
        ];
        for (reply, len) in replies {
            let frame = postcard::to_allocvec(&reply).expect("the reply encodes");
            assert!(reads::<RunReply>(&frame).contains(&len), "{:?}", frame[0]);
        }
    }

    #[test]
    fn a_length_past_the_frame_s_end_is_refused_ahead_of_a_buffer() {
        let most = postcard::to_allocvec(&usize::MAX).expect("the length encodes");
        let code = RecordKind::Task.code();
        let claimed = |tags: &[u8]| [tags, &most[..], &[0; 3]].concat();
        for tag in [7, 10] {
            assert_eq!(
                postcard::from_bytes::<RunRequest>(&claimed(&[tag])),
                Err(postcard::Error::DeserializeUnexpectedEnd),
                "request {tag}"
            );
        }
        for tags in [&[6][..], &[7], &[1, code]] {
            assert_eq!(
                postcard::from_bytes::<RunReply>(&claimed(tags)),
                Err(postcard::Error::DeserializeUnexpectedEnd),
                "reply {tags:?}"
            );
        }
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

        let mut later = task();
        later.schema_version = SchemaVersion::new(2).expect("a version");
        assert_eq!(
            postcard::to_allocvec(&RunReply::Record(Record::Task(later))),
            Err(postcard::Error::SerdeSerCustom),
            "a record that records::encode refuses fails the reply's serialization"
        );
    }

    fn fits_a_frame(bytes: &[u8]) -> bool {
        bytes.len() <= MAX_FRAME_BODY_LEN
    }

    fn stored_len(note: &Note) -> usize {
        encode(&Record::Note(note.clone()))
            .expect("a note within the bound encodes")
            .len()
    }

    /// The note's stored body reaches the inclusive limit of `MAX_BODY_LEN` bytes.
    fn longest_note() -> Note {
        let task = task();
        let id = NoteId::mint(at(10), 10).expect("a time inside the id range");
        let subject = SubjectId::mint(at(11), 11).expect("a time inside the id range");
        let body = ContentHash::of(b"frame");
        let mut note = Note::new(id, body, task.scope, task.compartment, at(12));
        let empty = stored_len(&note);
        note.subjects.push(subject);
        let each = stored_len(&note) - empty;
        note.subjects
            .resize((MAX_BODY_LEN - 200 - empty) / each, subject);
        while stored_len(&note) + each <= MAX_BODY_LEN - 140 {
            note.subjects.push(subject);
        }
        let rest = MAX_BODY_LEN - stored_len(&note);
        let fill = SourceId::new(&"c".repeat(rest - 3)).expect("a text within its bound");
        note.sources.push(Key::SourceCursor(fill));
        assert_eq!(stored_len(&note), MAX_BODY_LEN, "the note fills the bound");
        note
    }

    #[test]
    fn a_record_at_the_stored_bound_fills_one_frame() {
        let record = Record::Note(longest_note());
        let body = encode(&record).expect("the record encodes");
        assert_eq!(body.len(), MAX_BODY_LEN);
        let bytes = postcard::to_allocvec(&RunReply::Record(record.clone())).expect("encodes");
        assert_eq!(
            bytes.len(),
            MAX_FRAME_BODY_LEN,
            "the longest stored body and its envelope fill the frame's bound"
        );
        assert!(fits_a_frame(&bytes), "the reply passes the frame's check");
        assert_eq!(bytes, record_reply_bytes(RecordKind::Note.code(), &body));
        assert_eq!(
            postcard::from_bytes::<RunReply>(&bytes),
            Ok(RunReply::Record(record)),
            "the reader decodes the full frame"
        );
    }

    #[test]
    fn a_record_a_byte_past_the_stored_bound_reaches_no_frame() {
        let mut note = longest_note();
        let Some(Key::SourceCursor(text)) = note.sources.pop() else {
            panic!("the longest note ends with a cursor key");
        };
        let longer = format!("{}c", text.as_str());
        assert!(
            text.as_str().len() >= 1 << 7 && longer.len() < 1 << 14,
            "the text's length varint keeps two bytes, so the body grows by one byte"
        );
        let longer = SourceId::new(&longer).expect("a text within its bound");
        note.sources.push(Key::SourceCursor(longer));
        let body = postcard::to_allocvec(&(SchemaVersion::INITIAL.get(), &note))
            .expect("the tag and the note's fields encode");
        assert_eq!(body.len(), MAX_BODY_LEN + 1);
        let record = Record::Note(note);
        assert_eq!(
            encode(&record),
            Err(FormError::TooLarge),
            "the record's own bound refuses the body"
        );
        assert_eq!(
            postcard::to_allocvec(&RunReply::Record(record)),
            Err(postcard::Error::SerdeSerCustom),
            "the reply's serialization fails before a frame holds a byte"
        );

        assert_eq!(
            decode(RecordKind::Note, &body),
            Err(FormError::TooLarge),
            "the stored form's decode refuses the body for its length"
        );
        let forged = record_reply_bytes(RecordKind::Note.code(), &body);
        assert_eq!(forged.len(), MAX_FRAME_BODY_LEN + 1);
        assert!(!fits_a_frame(&forged), "the frame's check refuses it");
        assert_eq!(
            postcard::from_bytes::<RunReply>(&forged),
            Err(postcard::Error::SerdeDeCustom),
            "the reader's decode refuses it"
        );
    }

    #[test]
    fn a_tool_result_names_its_job_and_escapes_angle_brackets() {
        let job = correlation(7);
        assert_eq!(job.to_string(), "00000000000400000000000000000007");
        let stored = b"a <b> & &lt; \xFF </tool_result>";
        assert_eq!(stored.len(), 29);
        let want: &[u8] = b"<tool_result source=\"job 00000000000400000000000000000007\">\n\
            a &lt;b&gt; & &lt; \xFF &lt;/tool_result&gt;\n</tool_result>\n";
        assert_eq!(render_tool_result(job, stored), want);
        let empty: &[u8] =
            b"<tool_result source=\"job 00000000000400000000000000000007\">\n\n</tool_result>\n";
        assert_eq!(
            render_tool_result(job, b""),
            empty,
            "no text keeps both lines"
        );
        let every: Vec<u8> = (0..=u8::MAX).collect();
        let mut text = every.clone();
        text.splice(0x3E..=0x3E, *b"&gt;");
        text.splice(0x3C..=0x3C, *b"&lt;");
        let mut texts = vec![(every, text), (b"\n \n".to_vec(), b"\n \n".to_vec())];
        let stored: [&[u8]; 8] = [b"<", b">", b"&", b";", b"l", b"t", b"\xFF", b"\n"];
        let rendered: [&[u8]; 8] = [b"&lt;", b"&gt;", b"&", b";", b"l", b"t", b"\xFF", b"\n"];
        for triple in 0..512_usize {
            let places = [triple % 8, triple / 8 % 8, triple / 64];
            texts.push((
                places.map(|place| stored[place]).concat(),
                places.map(|place| rendered[place]).concat(),
            ));
        }
        for (stored, text) in texts {
            let want = [&empty[..60], &text, &empty[60..]].concat();
            assert_eq!(
                render_tool_result(job, &stored),
                want,
                "the stored bytes {stored:?}"
            );
        }
    }

    #[test]
    fn plain_job_output_keeps_capacity_below_twice_its_rendered_length() {
        let result = render_tool_result(correlation(7), &[b'x'; 4096]);
        assert!(
            result.capacity() < 2 * result.len(),
            "{} bytes reserved for {} bytes",
            result.capacity(),
            result.len()
        );
    }

    #[test]
    fn the_longest_job_read_renders_into_one_frame() {
        let widest = render_tool_result(correlation(7), b"<").len();
        assert_eq!(widest, 76 + 4, "the header and the footer take 76 bytes");
        for byte in 0..=u8::MAX {
            let len = render_tool_result(correlation(7), &[byte]).len();
            assert!(len <= widest, "the byte {byte:#04x} renders to {len} bytes");
        }
        for (stored_len, fits) in [
            (MAX_RESULT_STORED_LEN, true),
            (MAX_RESULT_STORED_LEN + 1, false),
        ] {
            let reply = RunReply::JobLog {
                bytes: render_tool_result(correlation(7), &vec![b'<'; stored_len]),
                next: u64::MAX,
            };
            let bytes = postcard::to_allocvec(&reply).expect("the reply encodes");
            assert_eq!(
                fits_a_frame(&bytes),
                fits,
                "{stored_len} stored bytes encode to {} bytes against the frame's {MAX_FRAME_BODY_LEN}",
                bytes.len()
            );
        }
    }

    fn varint_len(number: usize) -> usize {
        postcard::to_allocvec(&number)
            .expect("a number encodes")
            .len()
    }

    #[test]
    fn the_envelope_counts_the_longest_number_of_a_reply_variant() {
        let mut replies = replies();
        replies.push(RunReply::Refused(RunRefusal::Invalid));
        let highest = replies.iter().map(reply_tag).max().expect("a reply");
        let count = variant_count::<RunReply>();
        assert_eq!(
            usize::from(highest) + 1,
            count,
            "the listed replies reach the decoder's last variant"
        );
        assert_eq!(
            varint_len(count - 1) + size_of::<u8>() + varint_len(MAX_BODY_LEN),
            RECORD_REPLY_ENVELOPE_LEN,
            "a variant number, a kind code and the longest body's length fill the envelope"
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

    #[test]
    fn a_reply_fits_one_frame_up_to_the_encoded_bound() {
        let model = |len: usize| RunReply::Model(vec![0; len]);
        let context = |len: usize| {
            let versions = vec![GoalVersion::INITIAL; len];
            RunReply::WakeContext(WakeContext::new(task(), versions, vec![], vec![], vec![]))
        };
        let pending = |len: usize| {
            let versions = vec![GoalVersion::INITIAL; len];
            let event = |draw| EventId::mint(at(5), draw).expect("a time inside the id range");
            let events = (0..64).map(event).collect();
            RunReply::WakeContext(WakeContext::new(task(), versions, vec![], vec![], events))
        };
        let replies: [(&str, &dyn Fn(usize) -> RunReply); 3] = [
            ("a model reply", &model),
            ("a wake context", &context),
            ("a wake context with pending events", &pending),
        ];
        for (name, reply_of) in replies {
            let encoded = |len: usize| {
                let reply = reply_of(len);
                let bytes = postcard::to_allocvec(&reply).expect("the reply encodes");
                (reply, bytes.len())
            };
            let envelope = encoded(MAX_FRAME_BODY_LEN).1 - MAX_FRAME_BODY_LEN;
            let payload = MAX_FRAME_BODY_LEN - envelope;
            let ends = [
                (payload, MAX_FRAME_BODY_LEN, true),
                (payload + 1, MAX_FRAME_BODY_LEN + 1, false),
            ];
            for (len, want, fits) in ends {
                let (reply, bytes) = encoded(len);
                assert_eq!(bytes, want, "the encoder's bytes of {name} of {len}");
                assert_eq!(
                    reply.fits_one_frame(),
                    fits,
                    "{bytes} encoded bytes of {name}"
                );
            }
        }
        let mut later = task();
        later.schema_version = SchemaVersion::new(2).expect("a version");
        let refused = RunReply::Record(Record::Task(later));
        assert!(
            !refused.fits_one_frame(),
            "a reply that fails to encode fits no frame"
        );
        let mut room = FrameRoom(3);
        assert_eq!(room.try_extend(&[0; 2]), Ok(()));
        assert!(room.try_extend(&[0; 2]).is_err(), "a write past the room");
        assert_eq!(room.try_push(0), Ok(()));
        assert!(room.try_push(0).is_err(), "a byte past the room");
    }
}
