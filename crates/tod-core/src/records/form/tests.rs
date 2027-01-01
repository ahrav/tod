use super::{FORM_LEVEL, FormError, decode, encode, whole};
use crate::port_error::{PortError, PortErrorKind};
use crate::ports::record_store::{Record, RecordKind};
use crate::records::text::tests::HIDDEN;
use crate::records::{
    Alias, AliasSet, Authority, Budget, CancelRule, Cause, Claim, ClaimId, ClaimState, CommitId,
    CompartmentId, Component, ComponentName, ComponentVersion, Connection, ConnectionId,
    ConnectionState, ConnectorName, ConnectorVersion, ContentHash, CorrelationId, Cost,
    CredentialRef, DeliveredBy, DeliveryId, DeliveryKey, DestinationId, EffectKind, Event, EventId,
    EventKind, EventStatus, EvidenceRef, FaultClass, FaultCode, FencingToken, GoalVersion, Hold,
    InstructionVersion, IntakeFailure, Key, Link, LinkId, LinkKind, Locator, ModelVersion, Note,
    NoteId, Operation, OperationId, OperationState, Origin, Outcome, PayloadRef, Position, Purpose,
    Receipt, RunId, SchemaVersion, Scope, ScopeId, ScopeName, ScopeState, Serves, SourceCursor,
    SourceId, Spend, Statement, Subject, SubjectId, SubjectKind, Task, TaskId, TaskState,
    Timestamp, TraceEntry, TraceId, TraceKind, Trigger, Wait, WaitState, WorkerId,
};

pub(in crate::records) fn hex(text: &str) -> Vec<u8> {
    let digits: Vec<u8> = text.bytes().filter(|b| !b.is_ascii_whitespace()).collect();
    assert_eq!(digits.len() % 2, 0, "whole bytes in {text:?}");
    digits
        .chunks(2)
        .map(|pair| u8::from_str_radix(std::str::from_utf8(pair).unwrap(), 16).unwrap())
        .collect()
}

fn holds(haystack: &[u8], needle: &[u8]) -> bool {
    haystack
        .windows(needle.len())
        .any(|window| window == needle)
}

fn at(millis: u64) -> Timestamp {
    Timestamp::from_millis(millis)
}

fn text<T>(make: impl FnOnce(&str) -> Result<T, crate::records::TextError>, text: &str) -> T {
    make(text).expect("a valid literal text")
}

fn text_of_row<T>(
    row: &str,
    make: impl FnOnce(&str) -> Result<T, crate::records::TextError>,
    text: &str,
) -> T {
    make(text).unwrap_or_else(|refusal| panic!("{row} refuses {text:?}: {refusal}"))
}

// Each golden id differs from its byte reversal, so the goldens detect a reversed id encoding.
fn scope_id() -> ScopeId {
    ScopeId::from_bytes(*b"Scope id 0000001")
}
fn parent_scope() -> ScopeId {
    ScopeId::from_bytes(*b"Scope id 0000002")
}
fn compartment() -> CompartmentId {
    CompartmentId::of(ScopeId::from_bytes(*b"Compartment 0003"))
}
fn other_compartment() -> CompartmentId {
    CompartmentId::of(ScopeId::from_bytes(*b"Compartment 0004"))
}
fn event_id() -> EventId {
    EventId::from_bytes(*b"Event id 0000005")
}
fn task_id() -> TaskId {
    TaskId::from_bytes(*b"Task id 00000006")
}
fn parent_task() -> TaskId {
    TaskId::from_bytes(*b"Task id 00000007")
}
fn correlation() -> CorrelationId {
    CorrelationId::from_bytes(*b"Correlation 0008")
}
fn trace_id() -> TraceId {
    TraceId::from_bytes(*b"Trace id 0000009")
}
fn run_id() -> RunId {
    RunId::from_bytes(*b"Run id 000000010")
}
fn subject_id() -> SubjectId {
    SubjectId::from_bytes(*b"Subject id 00011")
}
fn other_subject() -> SubjectId {
    SubjectId::from_bytes(*b"Subject id 00012")
}
fn link_id() -> LinkId {
    LinkId::from_bytes(*b"Link id 00000013")
}
fn claim_id() -> ClaimId {
    ClaimId::from_bytes(*b"Claim id 0000014")
}
fn worker_id() -> WorkerId {
    WorkerId::from_bytes(*b"Worker id 000015")
}
fn note_id() -> NoteId {
    NoteId::from_bytes(*b"Note id 00000016")
}
fn other_correlation() -> CorrelationId {
    CorrelationId::from_bytes(*b"Correlation 0018")
}
fn operation_id() -> OperationId {
    OperationId::from_bytes(*b"Operation id, 32 bytes, 00000017")
}

const FAULT_CLASSES: [FaultClass; 10] = [
    FaultClass::InvalidInput,
    FaultClass::Unauthorized,
    FaultClass::DeniedByPolicy,
    FaultClass::NotFound,
    FaultClass::Conflict,
    FaultClass::RateLimited,
    FaultClass::Timeout,
    FaultClass::Unavailable,
    FaultClass::UnknownOutcome,
    FaultClass::InternalFault,
];

/// Every `PortErrorKind`, in declaration order.
const PORT_ERROR_KINDS: [PortErrorKind; 3] = [
    PortErrorKind::Unavailable,
    PortErrorKind::Refused,
    PortErrorKind::OutcomeUnknown,
];

/// The hash whose 32 bytes are `bytes`, read through its stored form, which is the bytes with no length.
fn hash_of_bytes(bytes: [u8; 32]) -> ContentHash {
    let hash: ContentHash = whole(&bytes).expect("a hash is any 32 bytes");
    assert_eq!(hash.as_bytes(), &bytes);
    hash
}

fn hash(byte: u8) -> ContentHash {
    hash_of_bytes(core::array::from_fn(|i| byte.wrapping_add(i as u8)))
}

/// The minted id types, built by `mint` so that a seeded id is made apart from the decoder under test.
trait Minted: serde::de::DeserializeOwned + PartialEq + core::fmt::Debug {
    fn mint(at: Timestamp, draw: u128) -> Option<Self>;
}

macro_rules! minted {
    ($($name:ident),+) => {$(
        impl Minted for $name {
            fn mint(at: Timestamp, draw: u128) -> Option<Self> {
                $name::mint(at, draw)
            }
        }
    )+};
}

minted!(
    ScopeId,
    EventId,
    TaskId,
    RunId,
    TraceId,
    SubjectId,
    LinkId,
    ClaimId,
    CorrelationId,
    WorkerId,
    NoteId
);

/// The id whose 16 bytes, most significant first, are `bytes`: their first 6 bytes as the time and the other
/// 10 as the draw. The id's stored form is asserted to be `bytes`.
fn minted<T: Minted>(bytes: [u8; 16]) -> T {
    let bits = u128::from_be_bytes(bytes);
    let millis = u64::try_from(bits >> 80).expect("48 bits of time");
    let id = T::mint(at(millis), bits).expect("48 bits of time are inside the id range");
    assert_eq!(whole::<T>(&bytes).as_ref(), Ok(&id), "{bytes:02x?}");
    id
}

fn delivery(source: &str, key: &str) -> DeliveryId {
    DeliveryId::new(text(SourceId::new, source), text(DeliveryKey::new, key))
}

fn tracker() -> DestinationId {
    text(DestinationId::new, "tracker")
}

/// One record of each kind with every optional field set and every list holding two members.
fn full(kind: RecordKind) -> Record {
    let mut record = plain(kind);
    match &mut record {
        Record::Scope(scope) => {
            scope.authority = Authority::empty()
                .with_read(other_compartment())
                .with_read(scope.compartment)
                .with_publish(tracker())
                .with_publish(text(DestinationId::new, "mail"));
            scope.parent = Some(parent_scope());
            scope.goal_version = GoalVersion::new(3).unwrap();
            scope.name = text(ScopeName::new, "builds");
            let aliases = [text(Alias::new, "nightly"), text(Alias::new, "CI")];
            scope.aliases = AliasSet::new(aliases).unwrap();
            scope.purpose = Some(text(Purpose::new, "Keep the build green."));
            scope.state = ScopeState::Archived;
            scope.paused_at = Some(at(500));
        }
        Record::Event(event) => {
            event.subjects = vec![other_subject(), subject_id()];
            event.status = EventStatus::Handled;
            event.task = Some(task_id());
            event.correlation_id = Some(correlation());
            event.delivered_by = DeliveredBy::Connection(text(ConnectionId::new, "intake"));
        }
        Record::Task(task) => {
            task.parent_task = Some(parent_task());
            task.serves = Serves::Finding(subject_id());
            task.lease_holder = Some(worker_id());
            task.fencing_token = FencingToken::new(4).unwrap();
            task.state = TaskState::Running;
            task.lease_expires_at = Some(at(300));
            task.exposed = true;
            task.read_private = true;
            task.woken = true;
            task.grants_since_step = 3;
        }
        Record::Wait(_) => unreachable!("a wait has no optional field and no list"),
        Record::Operation(operation) => {
            operation.receipt = Some(text(Receipt::new, "receipt-1"));
            operation.state = OperationState::Confirmed;
        }
        Record::TraceEntry(entry) => {
            entry.model_version = Some(text(ModelVersion::new, "model-2"));
            entry.instruction_version = Some(text(InstructionVersion::new, "brief-3"));
            entry.payload_ref = PayloadRef::Fetchable {
                locator: text(Locator::new, "mail:42"),
                hash: hash(0x60),
            };
            entry.trace = Some(TraceId::from_bytes(*b"Trace id 0000018"));
            entry.cause = Cause::By(Key::Event(event_id()));
            entry.inputs = vec![Key::Operation(operation_id()), Key::Wait(correlation())];
            entry.started_at = Some(at(600));
            entry.ended_at = Some(at(601));
            entry.component = Some(Component::new(
                text(ComponentName::new, "kernel"),
                text(ComponentVersion::new, "0.1.0"),
            ));
            entry.outcome = Some(Outcome::failed(
                FaultClass::UnknownOutcome,
                text(FaultCode::new, "lost-response"),
            ));
        }
        Record::Subject(subject) => {
            subject.aliases = vec![text(Alias::new, "CI #7"), text(Alias::new, "flaky")];
        }
        Record::Link(link) => {
            link.evidence = vec![
                EvidenceRef::Trace(trace_id()),
                EvidenceRef::Blob(hash(0x70)),
            ];
            link.checked_commit = Some(text(CommitId::new, "abc123"));
        }
        Record::Claim(claim) => {
            claim.evidence = vec![
                EvidenceRef::Event(event_id()),
                EvidenceRef::Trace(trace_id()),
            ];
            claim.state = ClaimState::Disputed;
        }
        Record::SourceCursor(cursor) => {
            cursor.position = Position::new(9).unwrap();
            cursor.checked_at = Some(at(400));
            let failure = PortError::new(PortErrorKind::OutcomeUnknown, "lost");
            cursor.last_failure = Some(IntakeFailure::new(at(401), failure));
            cursor.pending_after_ms = 60_001;
            cursor.pending_alert_at = Some(at(402));
        }
        Record::Note(note) => {
            note.subjects = vec![subject_id(), other_subject()];
            note.sources = vec![
                Key::Event(event_id()),
                Key::SourceCursor(text(SourceId::new, "ci")),
            ];
        }
        Record::Spend(spend) => {
            spend.settled = Cost::from_billionths(9);
            let linked = Hold::new(correlation(), Cost::from_billionths(5), at(600));
            spend.holds = vec![
                Hold {
                    call: Some((run_id(), 4)),
                    ..linked
                },
                Hold::new(other_correlation(), Cost::from_billionths(7), at(601)),
            ];
        }
        Record::Connection(connection) => {
            connection.definition = Some(hash(0x90));
            connection.credentials = vec![
                text(CredentialRef::new, "tracker-token"),
                text(CredentialRef::new, "intake-key"),
            ];
            connection.state = ConnectionState::Admitted;
        }
    }
    record
}

/// One record of each kind as its constructor builds it.
fn plain(kind: RecordKind) -> Record {
    let (scope, compartment, created) = (scope_id(), compartment(), at(200));
    match kind {
        RecordKind::Scope => {
            let budget = Budget::capped_at(Cost::from_billionths(300));
            Record::Scope(Scope::new(
                scope,
                Authority::empty(),
                budget,
                compartment,
                created,
            ))
        }
        RecordKind::Event => Record::Event(Event::new(
            event_id(),
            delivery("ci", "run-7"),
            text(EventKind::new, "build.failed"),
            hash(0x10),
            scope,
            compartment,
            created,
        )),
        RecordKind::Task => Record::Task(Task::new(
            task_id(),
            Serves::Goal,
            scope,
            compartment,
            created,
        )),
        RecordKind::Wait => Record::Wait(Wait::new(
            correlation(),
            task_id(),
            Trigger::CompletionEvent,
            at(500),
            CancelRule::WithTask,
            scope,
            compartment,
            created,
        )),
        RecordKind::Operation => Record::Operation(Operation::new(
            operation_id(),
            task_id(),
            hash(0x20),
            tracker(),
            scope,
            compartment,
            created,
        )),
        RecordKind::TraceEntry => Record::TraceEntry(TraceEntry::new(
            trace_id(),
            task_id(),
            run_id(),
            text(TraceKind::new, "request"),
            PayloadRef::Stored(hash(0x30)),
            Cost::from_billionths(7),
            scope,
            compartment,
            created,
        )),
        RecordKind::Subject => Record::Subject(Subject::new(
            subject_id(),
            text(SubjectKind::new, "finding"),
            scope,
            compartment,
            created,
        )),
        RecordKind::Link => Record::Link(Link::new(
            link_id(),
            subject_id(),
            other_subject(),
            text(LinkKind::new, "caused_by"),
            Origin::Agent,
            scope,
            compartment,
            created,
        )),
        RecordKind::Claim => Record::Claim(Claim::new(
            claim_id(),
            subject_id(),
            text(Statement::new, "The test fails."),
            run_id(),
            true,
            scope,
            compartment,
            created,
        )),
        RecordKind::SourceCursor => Record::SourceCursor(SourceCursor::new(
            text(SourceId::new, "ci"),
            60_000,
            scope,
            compartment,
            created,
        )),
        RecordKind::Note => Record::Note(Note::new(
            note_id(),
            hash(0x40),
            scope,
            compartment,
            created,
        )),
        RecordKind::Spend => Record::Spend(Spend::new(scope, compartment, created)),
        RecordKind::Connection => Record::Connection(Connection::new(
            text(ConnectionId::new, "intake"),
            text(ConnectorName::new, "intake-spool"),
            text(ConnectorVersion::new, "1"),
            hash(0x80),
            scope,
            compartment,
            created,
        )),
    }
}

fn check_golden(kind: RecordKind, record: &Record, golden: &str) {
    let bytes = hex(golden);
    assert_eq!(encode(record), Ok(bytes.clone()), "{kind:?}");
    assert_eq!(decode(kind, &bytes).as_ref(), Ok(record), "{kind:?}");
    assert!(
        holds(&bytes, &record.key().to_bytes()),
        "{kind:?} holds its key bytes"
    );
}

/// One golden body for each shape of each kind: `full` sets every optional field and puts two members in every
/// list, and `plain` is the record as its constructor builds it. A `Wait` has one shape.
macro_rules! goldens {
    ($($name:ident: $kind:ident, $shape:ident, $hex:literal;)+) => {
        mod golden {
            use super::{RecordKind, check_golden, full, plain};
            $(
                #[test]
                fn $name() {
                    check_golden(RecordKind::$kind, &$shape(RecordKind::$kind), $hex);
                }
            )+
        }

        const GOLDENS: &[(RecordKind, &str, &str)] =
            &[$((RecordKind::$kind, stringify!($shape), $hex)),+];
    };
}

goldens! {
    scope_plain: Scope, plain, "0153636f7065206964203030303030303100010000ac02203533363336663730\
        3635323036393634323033303330333033303330333033310000000053636f70\
        652069642030303030303031436f6d706172746d656e742030303033c80101";
    scope_full: Scope, full, "0153636f706520696420303030303030310153636f7065206964203030303030\
        30320302436f6d706172746d656e742030303033436f6d706172746d656e7420\
        3030303402046d61696c07747261636b6572ac02066275696c64730202434907\
        6e696768746c7901154b65657020746865206275696c6420677265656e2e0101\
        f40353636f70652069642030303030303031436f6d706172746d656e74203030\
        3033c80101";
    event_plain: Event, plain, "024576656e7420696420303030303030350263690572756e2d37000c6275696c\
        642e6661696c6564101112131415161718191a1b1c1d1e1f2021222324252627\
        28292a2b2c2d2e2f00000053636f70652069642030303030303031436f6d7061\
        72746d656e742030303033c8010200";
    event_full: Event, full, "024576656e7420696420303030303030350263690572756e2d37025375626a65\
        63742069642030303031325375626a6563742069642030303031310c6275696c\
        642e6661696c6564101112131415161718191a1b1c1d1e1f2021222324252627\
        28292a2b2c2d2e2f01015461736b20696420303030303030303601436f727265\
        6c6174696f6e203030303853636f70652069642030303030303031436f6d7061\
        72746d656e742030303033c801020206696e74616b65";
    task_plain: Task, plain, "015461736b2069642030303030303030360000000000000000000053636f7065\
        2069642030303030303031436f6d706172746d656e742030303033c80101";
    task_full: Task, full, "015461736b206964203030303030303036015461736b20696420303030303030\
        3037015375626a65637420696420303030313101576f726b6572206964203030\
        30303135040101ac020101010353636f70652069642030303030303031436f6d\
        706172746d656e742030303033c80101";
    wait_plain: Wait, plain, "01436f7272656c6174696f6e20303030385461736b2069642030303030303030\
        3600f403000053636f70652069642030303030303031436f6d706172746d656e\
        742030303033c80101";
    operation_plain: Operation, plain, "014f7065726174696f6e2069642c2033322062797465732c2030303030303031\
        375461736b206964203030303030303036202122232425262728292a2b2c2d2e\
        2f303132333435363738393a3b3c3d3e3f000007747261636b657253636f7065\
        2069642030303030303031436f6d706172746d656e742030303033c80101";
    operation_full: Operation, full, "014f7065726174696f6e2069642c2033322062797465732c2030303030303031\
        375461736b206964203030303030303036202122232425262728292a2b2c2d2e\
        2f303132333435363738393a3b3c3d3e3f0109726563656970742d3102077472\
        61636b657253636f70652069642030303030303031436f6d706172746d656e74\
        2030303033c80101";
    trace_entry_plain: TraceEntry, plain, "02547261636520696420303030303030395461736b2069642030303030303030\
        3652756e20696420303030303030303130077265717565737400000030313233\
        3435363738393a3b3c3d3e3f404142434445464748494a4b4c4d4e4f0753636f\
        70652069642030303030303031436f6d706172746d656e742030303033c80102\
        00010000000000";
    trace_entry_full: TraceEntry, full, "02547261636520696420303030303030395461736b2069642030303030303030\
        3652756e20696420303030303030303130077265717565737401076d6f64656c\
        2d32010762726965662d3301076d61696c3a3432606162636465666768696a6b\
        6c6d6e6f707172737475767778797a7b7c7d7e7f0753636f7065206964203030\
        3030303031436f6d706172746d656e742030303033c801020154726163652069\
        64203030303030313802014576656e74206964203030303030303502044f7065\
        726174696f6e2069642c2033322062797465732c20303030303030313703436f\
        7272656c6174696f6e203030303801d80401d90401066b65726e656c05302e31\
        2e300101080d6c6f73742d726573706f6e7365";
    subject_plain: Subject, plain, "015375626a656374206964203030303131000766696e64696e6753636f706520\
        69642030303030303031436f6d706172746d656e742030303033c80101";
    subject_full: Subject, full, "015375626a6563742069642030303031310205434920233705666c616b790766\
        696e64696e6753636f70652069642030303030303031436f6d706172746d656e\
        742030303033c80101";
    link_plain: Link, plain, "014c696e6b2069642030303030303031335375626a6563742069642030303031\
        315375626a656374206964203030303132096361757365645f62790100005363\
        6f70652069642030303030303031436f6d706172746d656e742030303033c801\
        01";
    link_full: Link, full, "014c696e6b2069642030303030303031335375626a6563742069642030303031\
        315375626a656374206964203030303132096361757365645f62790102015472\
        616365206964203030303030303902707172737475767778797a7b7c7d7e7f80\
        8182838485868788898a8b8c8d8e8f010661626331323353636f706520696420\
        30303030303031436f6d706172746d656e742030303033c80101";
    claim_plain: Claim, plain, "01436c61696d20696420303030303031345375626a6563742069642030303031\
        310f5468652074657374206661696c732e52756e206964203030303030303031\
        3000010053636f70652069642030303030303031436f6d706172746d656e7420\
        30303033c80101";
    claim_full: Claim, full, "01436c61696d20696420303030303031345375626a6563742069642030303031\
        310f5468652074657374206661696c732e52756e206964203030303030303031\
        3002004576656e74206964203030303030303501547261636520696420303030\
        30303039010253636f70652069642030303030303031436f6d706172746d656e\
        742030303033c80101";
    source_cursor_plain: SourceCursor, plain, "01026369000000e0d403e0d4030053636f70652069642030303030303031436f6d706172\
        746d656e742030303033c80101";
    source_cursor_full: SourceCursor, full, "010263690901900301910302046c6f7374e0d403e1d40301920353636f706520696420303030\
        30303031436f6d706172746d656e742030303033c80101";
    note_plain: Note, plain, "014e6f74652069642030303030303031360000404142434445464748494a4b4c\
        4d4e4f505152535455565758595a5b5c5d5e5f53636f70652069642030303030\
        303031436f6d706172746d656e742030303033c80101";
    note_full: Note, full, "014e6f7465206964203030303030303136025375626a65637420696420303030\
        31315375626a65637420696420303030313202014576656e7420696420303030\
        3030303509026369404142434445464748494a4b4c4d4e4f5051525354555657\
        58595a5b5c5d5e5f53636f70652069642030303030303031436f6d706172746d\
        656e742030303033c80101";
    spend_plain: Spend, plain, "03000053636f70652069642030303030303031436f6d706172746d656e742030\
        303033c80103";
    spend_full: Spend, full, "030902436f7272656c6174696f6e203030303805d8040152756e206964203030\
        3030303030313004436f7272656c6174696f6e203030313807d9040053636f70\
        652069642030303030303031436f6d706172746d656e742030303033c80103";
    connection_plain: Connection, plain, "0106696e74616b650c696e74616b652d73706f6f6c0131808182838485868788\
        898a8b8c8d8e8f909192939495969798999a9b9c9d9e9f00000053636f706520\
        69642030303030303031436f6d706172746d656e742030303033c80101";
    connection_full: Connection, full, "0106696e74616b650c696e74616b652d73706f6f6c0131808182838485868788\
        898a8b8c8d8e8f909192939495969798999a9b9c9d9e9f019091929394959697\
        98999a9b9c9d9e9fa0a1a2a3a4a5a6a7a8a9aaabacadaeaf020d747261636b65\
        722d746f6b656e0a696e74616b652d6b65790153636f70652069642030303030\
        303031436f6d706172746d656e742030303033c80101";
}

pub(in crate::records) const LEVEL_1_GOLDENS: [(RecordKind, &str, &str); 6] = [
    (
        RecordKind::Event,
        "plain",
        "014576656e7420696420303030303030350263690572756e2d37000c6275696c\
        642e6661696c6564101112131415161718191a1b1c1d1e1f2021222324252627\
        28292a2b2c2d2e2f00000053636f70652069642030303030303031436f6d7061\
        72746d656e742030303033c80101",
    ),
    (
        RecordKind::Event,
        "full",
        "014576656e7420696420303030303030350263690572756e2d37025375626a65\
        63742069642030303031325375626a6563742069642030303031310c6275696c\
        642e6661696c6564101112131415161718191a1b1c1d1e1f2021222324252627\
        28292a2b2c2d2e2f01015461736b20696420303030303030303601436f727265\
        6c6174696f6e203030303853636f70652069642030303030303031436f6d7061\
        72746d656e742030303033c80101",
    ),
    (
        RecordKind::TraceEntry,
        "plain",
        "01547261636520696420303030303030395461736b2069642030303030303030\
        3652756e20696420303030303030303130077265717565737400000030313233\
        3435363738393a3b3c3d3e3f404142434445464748494a4b4c4d4e4f0753636f\
        70652069642030303030303031436f6d706172746d656e742030303033c80101",
    ),
    (
        RecordKind::TraceEntry,
        "full",
        "01547261636520696420303030303030395461736b2069642030303030303030\
        3652756e20696420303030303030303130077265717565737401076d6f64656c\
        2d32010762726965662d3301076d61696c3a3432606162636465666768696a6b\
        6c6d6e6f707172737475767778797a7b7c7d7e7f0753636f7065206964203030\
        3030303031436f6d706172746d656e742030303033c80101",
    ),
    (
        RecordKind::Spend,
        "plain",
        "01000053636f70652069642030303030303031436f6d706172746d656e742030\
        303033c80101",
    ),
    (
        RecordKind::Spend,
        "full",
        "010902436f7272656c6174696f6e203030303805d804436f7272656c6174696f\
        6e203030313807d90453636f70652069642030303030303031436f6d70617274\
        6d656e742030303033c80101",
    ),
];

fn level_1_bodies() -> impl Iterator<Item = (RecordKind, Vec<u8>)> {
    LEVEL_1_GOLDENS
        .iter()
        .map(|&(kind, _, golden)| (kind, hex(golden)))
}

fn every_body() -> impl Iterator<Item = (RecordKind, Vec<u8>)> {
    golden_bodies().chain(level_1_bodies())
}

fn filled(kind: RecordKind, shape: &str) -> Record {
    with_fill(if shape == "plain" {
        plain(kind)
    } else {
        full(kind)
    })
}

fn with_fill(mut record: Record) -> Record {
    match &mut record {
        Record::Event(event) => event.delivered_by = DeliveredBy::Unrecorded,
        Record::TraceEntry(entry) => {
            entry.trace = None;
            entry.cause = Cause::Legacy;
            entry.inputs = Vec::new();
            entry.started_at = None;
            entry.ended_at = None;
            entry.component = None;
            entry.outcome = None;
        }
        Record::Spend(spend) => {
            for hold in &mut spend.holds {
                hold.call = None;
            }
        }
        other => panic!("{:?} has no level 1 golden of its own", other.kind()),
    }
    record
}

fn trailing_fill(kind: RecordKind) -> Vec<u8> {
    match kind {
        RecordKind::Event => vec![0],
        RecordKind::TraceEntry => vec![0; 7],
        RecordKind::Spend => vec![],
        other => panic!("{other:?} has no fill"),
    }
}

/// `refilled` returns `fields`, the `Spend` fields ahead of `schema_version`, with the `old` bytes behind each
/// hold's `reserved_at` replaced by `new`.
fn refilled(fields: &[u8], old: &[u8], new: &[u8]) -> Vec<u8> {
    let past_varint = |at: usize| {
        let len = fields[at..].iter().position(|byte| byte & 0x80 == 0);
        at + len.expect("a varint ends") + 1
    };
    let holds_at = past_varint(0);
    let mut at = past_varint(holds_at);
    let count: u64 = whole(&fields[holds_at..at]).expect("a count of holds");
    let mut out = fields[..at].to_vec();
    for _ in 0..count {
        let end = past_varint(past_varint(at + 16));
        out.extend_from_slice(&fields[at..end]);
        at = end + old.len();
        assert_eq!(fields[end..at], *old, "the bytes behind a hold's time");
        out.extend_from_slice(new);
    }
    out.extend_from_slice(&fields[at..]);
    out
}

fn raised(kind: RecordKind, body: &[u8]) -> Vec<u8> {
    let level = u8::try_from(kind.level().get()).expect("a one-byte level");
    let mut fields = body[1..body.len() - 1].to_vec();
    if kind == RecordKind::Spend {
        fields = refilled(&fields, &[], &[0]);
    }
    [&[level][..], &fields, &[level], &trailing_fill(kind)].concat()
}

#[test]
fn each_level_1_golden_reads_through_the_fill_and_writes_at_its_kind_s_level() {
    let lengths = LEVEL_1_GOLDENS.map(|(kind, shape, golden)| (kind, shape, hex(golden).len()));
    assert_eq!(
        lengths,
        [
            (RecordKind::Event, "plain", 110),
            (RecordKind::Event, "full", 174),
            (RecordKind::TraceEntry, "plain", 128),
            (RecordKind::TraceEntry, "full", 152),
            (RecordKind::Spend, "plain", 38),
            (RecordKind::Spend, "full", 76),
        ]
    );
    for (kind, shape, golden) in LEVEL_1_GOLDENS {
        let bytes = hex(golden);
        assert_eq!(
            (bytes[0], bytes[bytes.len() - 1]),
            (1, 1),
            "{kind:?} {shape}"
        );
        let record = filled(kind, shape);
        assert_eq!(
            decode(kind, &bytes).as_ref(),
            Ok(&record),
            "{kind:?} {shape}"
        );
        assert_eq!(
            encode(&record),
            Ok(raised(kind, &bytes)),
            "{kind:?} {shape}"
        );
    }
}

#[test]
fn a_filled_record_differs_from_a_new_one_in_cause_alone() {
    let (kind, shape, golden) = LEVEL_1_GOLDENS[0];
    assert_eq!((kind, shape), (RecordKind::Event, "plain"));
    assert_eq!(decode(kind, &hex(golden)), Ok(plain(RecordKind::Event)));
    for (kind, shape, golden) in LEVEL_1_GOLDENS {
        if kind != RecordKind::TraceEntry {
            continue;
        }
        let Ok(Record::TraceEntry(legacy)) = decode(kind, &hex(golden)) else {
            panic!("the {shape} level 1 trace entry golden decodes");
        };
        let Record::TraceEntry(known) = filled(kind, shape) else {
            unreachable!("a trace entry fills to a trace entry");
        };
        let Record::TraceEntry(mut built) = plain(RecordKind::TraceEntry) else {
            unreachable!("plain(TraceEntry) is a trace entry");
        };
        built.model_version = known.model_version;
        built.instruction_version = known.instruction_version;
        built.payload_ref = known.payload_ref;
        assert_eq!(legacy.cause, Cause::Legacy, "{shape}");
        assert_eq!(built.cause, Cause::Unrecorded, "{shape}");
        assert_eq!(
            TraceEntry {
                cause: Cause::Unrecorded,
                ..legacy
            },
            built,
            "a filled entry differs from TraceEntry::new of its values in cause alone: {shape}"
        );
    }
}

#[test]
fn a_level_1_body_is_judged_at_level_1() {
    for (kind, shape, golden) in LEVEL_1_GOLDENS {
        let body = hex(golden);
        let last = body.len() - 1;
        assert_eq!(
            decode(kind, &replaced(&body, last, &[2])),
            Err(FormError::TagMismatch {
                kind,
                tag: 1,
                body: 2
            }),
            "version 2 under tag 1, {kind:?} {shape}"
        );
        assert_eq!(
            decode(kind, &replaced(&body, 0, &[0x81, 0x00])),
            Err(FormError::NotCanonical),
            "a padded tag 1, {kind:?} {shape}"
        );
        let created = [0xc8, 0x01];
        assert_eq!(body[last - 2..last], created, "{kind:?} {shape}");
        let padded_field = spliced(&body, &[0xc8, 0x01, 0x01], &[0xc8, 0x81, 0x00, 0x01]);
        assert_eq!(
            decode(kind, &padded_field),
            Err(FormError::NotCanonical),
            "a padded created_at, {kind:?} {shape}"
        );
        let current = encode(&filled(kind, shape)).expect("a filled record encodes");
        let (later, under_2) = match (kind, shape) {
            (RecordKind::Spend, "plain") => {
                let body = 3;
                let mismatch = FormError::TagMismatch { kind, tag: 1, body };
                (mismatch, FormError::Malformed)
            }
            (RecordKind::Spend, _) => (FormError::TrailingBytes, FormError::Malformed),
            _ => (FormError::TrailingBytes, FormError::Truncated),
        };
        assert_eq!(
            decode(kind, &replaced(&current, 0, &[1])),
            Err(later),
            "a body of the kind's level under tag 1, {kind:?} {shape}"
        );
        assert_eq!(
            decode(kind, &replaced(&body, 0, &[2])),
            Err(under_2),
            "a level 1 body under tag 2, {kind:?} {shape}"
        );
        for len in 0..body.len() {
            assert_eq!(
                decode(kind, &body[..len]),
                Err(FormError::Truncated),
                "{kind:?} {shape} cut at {len}"
            );
        }
    }
}

#[test]
fn a_level_1_body_is_refused_by_its_first_broken_rule() {
    use super::MAX_BODY_LEN;
    for (kind, shape, golden) in LEVEL_1_GOLDENS {
        let body = hex(golden);
        let last = body.len() - 1;
        let long = [&[1][..], &[0; MAX_BODY_LEN]].concat();
        assert_eq!(
            decode(kind, &long),
            Err(FormError::TooLarge),
            "tag 1 and {MAX_BODY_LEN} zero bytes, {kind:?} {shape}"
        );
        let mut followed = body.clone();
        followed.resize(MAX_BODY_LEN, 0);
        assert_eq!(
            decode(kind, &followed),
            Err(FormError::TrailingBytes),
            "{MAX_BODY_LEN} bytes are read, {kind:?} {shape}"
        );
        followed.push(0);
        assert_eq!(
            decode(kind, &followed),
            Err(FormError::TooLarge),
            "one byte past the bound, {kind:?} {shape}"
        );
        let later = replaced(&body, last, &[2]);
        let mismatch = FormError::TagMismatch {
            kind,
            tag: 1,
            body: 2,
        };
        assert_eq!(
            decode(kind, &[&later[..], &[0]].concat()),
            Err(FormError::TrailingBytes),
            "a trailing byte behind version 2 under tag 1, {kind:?} {shape}"
        );
        assert_eq!(
            decode(kind, &replaced(&later, 0, &[0x81, 0x00])),
            Err(mismatch),
            "a padded tag 1 over version 2, {kind:?} {shape}"
        );
        assert_eq!(
            decode(kind, &replaced(&body, last, &[0x82, 0x00])),
            Err(mismatch),
            "a padded version 2 under tag 1, {kind:?} {shape}"
        );
    }
}

fn level_1_event_of(count: usize) -> (Vec<u8>, Record) {
    let (kind, shape, golden) = LEVEL_1_GOLDENS[0];
    assert_eq!((kind, shape), (RecordKind::Event, "plain"));
    let body = hex(golden);
    let list_at = 26;
    let Record::Event(plain) = filled(kind, shape) else {
        unreachable!("an event fills to an event");
    };
    assert_eq!(
        body[..list_at],
        stored(&(1u64, &plain.id, &plain.delivery_id)),
        "the subject list follows the tag, the id and the delivery id"
    );
    assert_eq!(body[list_at], 0, "the plain golden's subject list is empty");
    let subjects = vec![subject_id(); count];
    let longer = replaced(&body, list_at, &stored(&subjects));
    (longer, Record::Event(Event { subjects, ..plain }))
}

#[test]
fn a_level_1_event_body_at_the_bound_reads_and_its_record_is_too_large() {
    use super::MAX_BODY_LEN;
    const AT_BOUND: usize = 65_529;
    let (body, record) = level_1_event_of(AT_BOUND);
    assert_eq!(body.len(), MAX_BODY_LEN);
    assert!(
        decode(RecordKind::Event, &body).as_ref() == Ok(&record),
        "a level 1 event body of {MAX_BODY_LEN} bytes fills to its record"
    );
    assert_eq!(encode(&record), Err(FormError::TooLarge));
    assert_eq!(record.validate_body(), Err(FormError::TooLarge));
    let (under, record) = level_1_event_of(AT_BOUND - 1);
    assert!(
        decode(RecordKind::Event, &under).as_ref() == Ok(&record),
        "a level 1 event body one subject below the bound fills to its record"
    );
    let raised = encode(&record).expect("the level 2 body stands under the bound");
    assert_eq!(raised.len(), under.len() + 1);
    let (over, _) = level_1_event_of(AT_BOUND + 1);
    assert_eq!(over.len(), MAX_BODY_LEN + 16);
    assert_eq!(decode(RecordKind::Event, &over), Err(FormError::TooLarge));
}

#[test]
fn every_shape_of_every_kind_has_a_golden() {
    assert_eq!(
        GOLDENS.len(),
        21 - 4 + 4 + 2 + 2,
        "the 21 goldens of the eleven kinds before Spend, the four level 1 goldens of Event and TraceEntry \
         moved to the frozen reader's table, their four level 2 goldens, the two goldens of Spend and the \
         two of Connection"
    );
    for kind in RecordKind::ALL {
        let shapes: Vec<&str> = GOLDENS
            .iter()
            .filter(|(of, _, _)| *of == kind)
            .map(|(_, shape, _)| *shape)
            .collect();
        let (options, lists) = shape(&plain(kind));
        assert!(options.iter().all(|set| !set), "{kind:?}");
        assert!(lists.iter().all(|len| *len == 0), "{kind:?}");
        // A kind with an optional field or a list has a full shape; at level 1 only `Wait` has neither.
        let has_full = !options.is_empty() || !lists.is_empty();
        assert_eq!(has_full, kind != RecordKind::Wait, "{kind:?}");
        let expected = if has_full {
            vec!["plain", "full"]
        } else {
            vec!["plain"]
        };
        assert_eq!(shapes, expected, "{kind:?}");
        if has_full {
            let (options, lists) = shape(&full(kind));
            assert!(options.iter().all(|set| *set), "{kind:?}");
            assert!(lists.iter().all(|len| *len == 2), "{kind:?}");
        }
    }
}

/// The full `Scope` golden, one literal for each field in field order, per the wire format of
/// <https://postcard.rs/wire/1.1/spec.html>.
#[test]
fn scope_golden_by_hand() {
    let fields: [&[u8]; 15] = [
        &[1],                                      // tag: the varint of level 1
        b"Scope id 0000001",                       // id: 16 bytes, no length
        &[&[1][..], b"Scope id 0000002"].concat(), // parent: Some, then the id
        &[3],                                      // goal_version: a rising counter, varint
        &[
            &[2][..], // authority.read: 2 members, sorted
            b"Compartment 0003",
            b"Compartment 0004",
            &[2], // authority.publish: 2 members, sorted
            &[4],
            b"mail",
            &[7],
            b"tracker",
        ]
        .concat(),
        &[0xac, 0x02],                   // budget.cap: 300 as a two-byte varint
        &[&[6][..], b"builds"].concat(), // name: a label with its length
        &[&[2, 2][..], b"CI", &[7], b"nightly"].concat(), // aliases: 2 members, sorted by their texts
        &[&[1, 21][..], b"Keep the build green."].concat(), // purpose: Some, then the text with its length
        &[1],                                               // state: Archived, variant 1
        &[1, 0xf4, 0x03],                                   // paused_at: Some(500)
        b"Scope id 0000001",                                // scope
        b"Compartment 0003",                                // compartment
        &[0xc8, 0x01],                                      // created_at: 200
        &[1],                                               // schema_version
    ];
    assert_eq!(encode(&full(RecordKind::Scope)), Ok(fields.concat()));
}

/// The full `SourceCursor` golden, one literal for each field in field order: a position, an optional time and
/// a port error, which appear in no other hand-written golden.
#[test]
fn source_cursor_golden_by_hand() {
    let fields: [&[u8]; 12] = [
        &[1],                                            // tag
        &[2, b'c', b'i'],                                // source: a bounded text with its length
        &[9],                                            // position: a varint
        &[1, 0x90, 0x03],                                // checked_at: Some(400)
        &[&[1, 0x91, 0x03, 2, 4][..], b"lost"].concat(), // last_failure: Some, at 401, OutcomeUnknown, detail
        &[0xe0, 0xd4, 0x03], // stale_after_ms: 60000 as a three-byte varint
        &[0xe1, 0xd4, 0x03], // pending_after_ms: 60001, apart from stale_after_ms
        &[1, 0x92, 0x03],    // pending_alert_at: Some(402)
        b"Scope id 0000001", // scope
        b"Compartment 0003", // compartment
        &[0xc8, 0x01],       // created_at
        &[1],                // schema_version
    ];
    assert_eq!(encode(&full(RecordKind::SourceCursor)), Ok(fields.concat()));
}

/// `WaitState::Open`, `trigger` and `cancel_rule` each encode as 0 in this fixture; the three settled states
/// distinguish the `state` byte from the `trigger` and `cancel_rule` bytes.
#[test]
fn a_wait_body_in_each_state_by_hand() {
    let states = [
        (WaitState::Open, 0),
        (WaitState::Completed, 1),
        (WaitState::TimedOut, 2),
        (WaitState::Cancelled, 3),
    ];
    for (state, number) in states {
        let Record::Wait(mut wait) = plain(RecordKind::Wait) else {
            unreachable!("plain(Wait) is a wait");
        };
        wait.state = state;
        let wait = Record::Wait(wait);
        let fields: [&[u8]; 11] = [
            &[1],                // tag
            b"Correlation 0008", // correlation_id
            b"Task id 00000006", // task
            &[0],                // trigger: CompletionEvent
            &[0xf4, 0x03],       // deadline: 500
            &[0],                // cancel_rule: WithTask
            &[number],           // state
            b"Scope id 0000001", // scope
            b"Compartment 0003", // compartment
            &[0xc8, 0x01],       // created_at
            &[1],                // schema_version
        ];
        assert_eq!(encode(&wait), Ok(fields.concat()), "{state:?}");
        assert_eq!(decode(RecordKind::Wait, &fields.concat()), Ok(wait));
    }
}

/// The full `Event` golden, one literal for each field in field order.
#[test]
fn event_golden_by_hand() {
    let hash: Vec<u8> = (0x10..0x30).collect();
    let level_1: [&[u8]; 13] = [
        &[1],                                                           // tag
        b"Event id 0000005",                                            // id
        &[&[2][..], b"ci", &[5], b"run-7"].concat(), // delivery_id: source, then key, each with its length
        &[&[2][..], b"Subject id 00012", b"Subject id 00011"].concat(), // subjects: a list in its order
        &[&[12][..], b"build.failed"].concat(), // kind: a label with its length
        &hash,                                  // payload_hash: 32 bytes, no length
        &[1],                                   // status: Handled, variant 1
        &[&[1][..], b"Task id 00000006"].concat(), // task: Some
        &[&[1][..], b"Correlation 0008"].concat(), // correlation_id: Some
        b"Scope id 0000001",                    // scope
        b"Compartment 0003",                    // compartment
        &[0xc8, 0x01],                          // created_at
        &[1],                                   // schema_version
    ];
    assert_eq!(
        decode(RecordKind::Event, &level_1.concat()),
        Ok(filled(RecordKind::Event, "full"))
    );
    let mut level_2 = level_1;
    level_2[0] = &[2];
    level_2[12] = &[2];
    let delivered_by = [&[2, 6][..], b"intake"].concat();
    let fields = [&level_2[..], &[&delivered_by[..]]].concat();
    assert_eq!(encode(&full(RecordKind::Event)), Ok(fields.concat()));
}

#[test]
fn spend_golden_by_hand() {
    let level_1: [&[u8]; 15] = [
        &[1],                // tag
        &[9],                // settled
        &[2],                // holds: a list of 2
        b"Correlation 0008", // the first hold's correlation
        &[5],                // its amount
        &[0xd8, 0x04],       // its reserved_at: 600
        &[],                 // its call: level 1 holds none
        b"Correlation 0018", // the second hold's correlation
        &[7],                // its amount
        &[0xd9, 0x04],       // its reserved_at: 601
        &[],                 // its call
        b"Scope id 0000001", // scope
        b"Compartment 0003", // compartment
        &[0xc8, 0x01],       // created_at
        &[1],                // schema_version
    ];
    let unlinked = filled(RecordKind::Spend, "full");
    assert_eq!(
        decode(RecordKind::Spend, &level_1.concat()).as_ref(),
        Ok(&unlinked)
    );
    let linked = [&[1][..], b"Run id 000000010", &[4]].concat();
    for (record, call) in [(unlinked, &[0][..]), (full(RecordKind::Spend), &linked)] {
        let mut level_3 = level_1;
        level_3[0] = &[3];
        level_3[6] = call;
        level_3[10] = &[0];
        level_3[14] = &[3];
        assert_eq!(encode(&record), Ok(level_3.concat()));
        assert_eq!(
            decode(RecordKind::Spend, &level_3.concat()).as_ref(),
            Ok(&record)
        );
    }
}

#[test]
fn a_spend_body_tagged_2_is_malformed() {
    let kind = RecordKind::Spend;
    let bodies = level_1_bodies().chain(golden_bodies());
    let bodies: Vec<_> = bodies.filter(|(of, _)| *of == kind).collect();
    assert_eq!(bodies.len(), 4, "two shapes at each of two levels");
    for (_, body) in bodies {
        let last = body.len() - 1;
        for version in [body[last], 2] {
            let tagged = replaced(&replaced(&body, last, &[version]), 0, &[2]);
            assert_eq!(
                decode(kind, &tagged),
                Err(FormError::Malformed),
                "version {version} under tag 2"
            );
        }
    }
    for bytes in [&[2][..], &[2, 0xff], &[2, 0, 0]] {
        assert_eq!(decode(kind, bytes), Err(FormError::Malformed));
    }
    let mut bytes = vec![2; super::MAX_BODY_LEN];
    assert_eq!(decode(kind, &bytes), Err(FormError::Malformed));
    bytes.push(2);
    assert_eq!(decode(kind, &bytes), Err(FormError::TooLarge));
}

#[test]
fn a_level_1_spend_row_of_55_187_smallest_holds_reads_and_is_too_large_at_level_3() {
    use super::MAX_BODY_LEN;
    let (kind, shape, golden) = LEVEL_1_GOLDENS[4];
    assert_eq!((kind, shape), (RecordKind::Spend, "plain"));
    let empty = hex(golden);
    let list_at = 2;
    assert_eq!(
        empty[..=list_at],
        [1, 0, 0],
        "the tag, nothing settled and an empty list of holds"
    );
    let smallest = |n: usize| {
        let id = CorrelationId::from_bytes((n as u128).to_be_bytes());
        (id, Cost::from_billionths(0), at(0))
    };
    assert_eq!(
        stored(&smallest(1)).len(),
        18,
        "an id of 16 bytes and two numbers of one byte each"
    );
    let level_1_row_of = |count: usize| {
        let holds: Vec<_> = (0..count).map(smallest).collect();
        replaced(&empty, list_at, &stored(&holds))
    };
    let encodes_again =
        |count| decode(kind, &level_1_row_of(count)).is_ok_and(|row| encode(&row).is_ok());
    let (mut largest, mut refused) = (0, MAX_BODY_LEN / 16);
    while refused - largest > 1 {
        let middle = usize::midpoint(largest, refused);
        if encodes_again(middle) {
            largest = middle;
        } else {
            refused = middle;
        }
    }
    let measured = [largest, largest + 1].map(|count| {
        let older = level_1_row_of(count);
        let row = decode(kind, &older).expect("the row reads from its level 1 bytes");
        let Record::Spend(spend) = &row else {
            unreachable!("a spend body reads as a spend row");
        };
        assert_eq!(spend.holds.len(), count);
        let level_3_len = stored(&(3u64, spend)).len();
        let written = encode(&row).map(|body| body.len());
        (count, older.len(), level_3_len, written)
    });
    assert_eq!(
        measured,
        [
            (55_186, 993_388, 1_048_574, Ok(1_048_574)),
            (55_187, 993_406, 1_048_593, Err(FormError::TooLarge)),
        ]
    );
}

#[test]
fn trace_entry_golden_by_hand() {
    let hash: Vec<u8> = (0x60..0x80).collect();
    let operation = b"Operation id, 32 bytes, 00000017";
    let fields: [&[u8]; 20] = [
        &[2],
        b"Trace id 0000009",
        b"Task id 00000006",
        b"Run id 000000010",
        &[&[7][..], b"request"].concat(),
        &[&[1, 7][..], b"model-2"].concat(),
        &[&[1, 7][..], b"brief-3"].concat(),
        &[&[1, 7][..], b"mail:42", &hash].concat(),
        &[7],
        b"Scope id 0000001",
        b"Compartment 0003",
        &[0xc8, 0x01],
        &[2],
        &[&[1][..], b"Trace id 0000018"].concat(),
        &[&[2, 1][..], b"Event id 0000005"].concat(),
        &[&[2, 4][..], operation, &[3], b"Correlation 0008"].concat(),
        &[1, 0xd8, 0x04],
        &[1, 0xd9, 0x04],
        &[&[1, 6][..], b"kernel", &[5], b"0.1.0"].concat(),
        &[&[1, 1, 8, 13][..], b"lost-response"].concat(),
    ];
    assert_eq!(encode(&full(RecordKind::TraceEntry)), Ok(fields.concat()));
}

fn bare<T>(value: &T, golden: &str)
where
    T: serde::Serialize + serde::de::DeserializeOwned + PartialEq + core::fmt::Debug,
{
    let bytes = hex(golden);
    assert_eq!(
        postcard::to_allocvec(value).ok(),
        Some(bytes.clone()),
        "{value:?}"
    );
    assert_eq!(whole::<T>(&bytes).as_ref(), Ok(value));
}

/// Each stored enum's goldens: the bare bytes of each variant, through a `match` with no catch-all arm, so an
/// added variant fails the build until it has a golden. Each row's sample is checked against its own pattern
/// and its own literal. A variant number equal to the row count decodes to `InvalidValue`.
macro_rules! variants {
    ($test:ident: $ty:ty { $($value:expr => $pattern:pat => $hex:literal,)+ }) => {
        #[test]
        fn $test() {
            fn golden(value: &$ty) -> &'static str {
                match value {
                    $($pattern => $hex,)+
                }
            }
            $(
                let value: $ty = $value;
                assert!(matches!(&value, $pattern), "{value:?} is a sample of its own row");
                assert_eq!(golden(&value), $hex, "{value:?}");
                bare(&value, $hex);
            )+
            let rows = [$($hex),+].len();
            let past_the_last = u8::try_from(rows).expect("fewer than 256 variants");
            assert_eq!(
                whole::<$ty>(&[past_the_last]),
                Err(FormError::InvalidValue),
                "variant number {past_the_last}"
            );
        }
    };
}

variants!(wait_state_variants: WaitState {
    WaitState::Open => WaitState::Open => "00",
    WaitState::Completed => WaitState::Completed => "01",
    WaitState::TimedOut => WaitState::TimedOut => "02",
    WaitState::Cancelled => WaitState::Cancelled => "03",
});
variants!(operation_state_variants: OperationState {
    OperationState::Intended => OperationState::Intended => "00",
    OperationState::Dispatched => OperationState::Dispatched => "01",
    OperationState::Confirmed => OperationState::Confirmed => "02",
    OperationState::Failed => OperationState::Failed => "03",
    OperationState::Unknown => OperationState::Unknown => "04",
});
variants!(claim_state_variants: ClaimState {
    ClaimState::Claimed => ClaimState::Claimed => "00",
    ClaimState::Verified => ClaimState::Verified => "01",
    ClaimState::Disputed => ClaimState::Disputed => "02",
});
variants!(task_state_variants: TaskState {
    TaskState::Pending => TaskState::Pending => "00",
    TaskState::Running => TaskState::Running => "01",
    TaskState::Waiting => TaskState::Waiting => "02",
    TaskState::Done => TaskState::Done => "03",
    TaskState::Cancelled => TaskState::Cancelled => "04",
});
variants!(event_status_variants: EventStatus {
    EventStatus::Pending => EventStatus::Pending => "00",
    EventStatus::Handled => EventStatus::Handled => "01",
});
variants!(scope_state_variants: ScopeState {
    ScopeState::Active => ScopeState::Active => "00",
    ScopeState::Archived => ScopeState::Archived => "01",
});
variants!(origin_variants: Origin {
    Origin::Extractor => Origin::Extractor => "00",
    Origin::Agent => Origin::Agent => "01",
    Origin::Owner => Origin::Owner => "02",
});
variants!(trigger_variants: Trigger {
    Trigger::CompletionEvent => Trigger::CompletionEvent => "00",
});
variants!(cancel_rule_variants: CancelRule {
    CancelRule::WithTask => CancelRule::WithTask => "00",
});
variants!(port_error_kind_variants: PortErrorKind {
    PortErrorKind::Unavailable => PortErrorKind::Unavailable => "00",
    PortErrorKind::Refused => PortErrorKind::Refused => "01",
    PortErrorKind::OutcomeUnknown => PortErrorKind::OutcomeUnknown => "02",
});
variants!(serves_variants: Serves {
    Serves::Goal => Serves::Goal => "00",
    Serves::Finding(subject_id()) => Serves::Finding(_) => "015375626a656374206964203030303131",
});
variants!(evidence_ref_variants: EvidenceRef {
    EvidenceRef::Event(event_id()) => EvidenceRef::Event(_) => "004576656e742069642030303030303035",
    EvidenceRef::Trace(trace_id()) => EvidenceRef::Trace(_) => "0154726163652069642030303030303039",
    EvidenceRef::Blob(hash(0x60)) => EvidenceRef::Blob(_) => "02606162636465666768696a6b6c6d6e6f707172737475767778797a7b7c7d7e7f",
});
variants!(payload_ref_variants: PayloadRef {
    PayloadRef::Stored(hash(0x60)) => PayloadRef::Stored(_) => "00606162636465666768696a6b6c6d6e6f707172737475767778797a7b7c7d7e7f",
    PayloadRef::Fetchable { locator: text(Locator::new, "mail:42"), hash: hash(0x60) }
        => PayloadRef::Fetchable { .. } => "01076d61696c3a3432606162636465666768696a6b6c6d6e6f707172737475767778797a7b7c7d7e7f",
});
variants!(cause_variants: Cause {
    Cause::Legacy => Cause::Legacy => "00",
    Cause::Unrecorded => Cause::Unrecorded => "01",
    Cause::By(Key::Event(event_id())) => Cause::By(_) => "02014576656e742069642030303030303035",
});
variants!(delivered_by_variants: DeliveredBy {
    DeliveredBy::Unrecorded => DeliveredBy::Unrecorded => "00",
    DeliveredBy::Internal => DeliveredBy::Internal => "01",
    DeliveredBy::Connection(text(ConnectionId::new, "intake")) => DeliveredBy::Connection(_) => "0206696e74616b65",
});
variants!(outcome_variants: Outcome {
    Outcome::Completed => Outcome::Completed => "00",
    Outcome::failed(FaultClass::UnknownOutcome, text(FaultCode::new, "lost-response"))
        => Outcome::Failed { .. } => "01080d6c6f73742d726573706f6e7365",
});
variants!(fault_class_variants: FaultClass {
    FaultClass::InvalidInput => FaultClass::InvalidInput => "00",
    FaultClass::Unauthorized => FaultClass::Unauthorized => "01",
    FaultClass::DeniedByPolicy => FaultClass::DeniedByPolicy => "02",
    FaultClass::NotFound => FaultClass::NotFound => "03",
    FaultClass::Conflict => FaultClass::Conflict => "04",
    FaultClass::RateLimited => FaultClass::RateLimited => "05",
    FaultClass::Timeout => FaultClass::Timeout => "06",
    FaultClass::Unavailable => FaultClass::Unavailable => "07",
    FaultClass::UnknownOutcome => FaultClass::UnknownOutcome => "08",
    FaultClass::InternalFault => FaultClass::InternalFault => "09",
});
variants!(key_variants: Key {
    Key::Scope(scope_id()) => Key::Scope(_) => "0053636f70652069642030303030303031",
    Key::Event(event_id()) => Key::Event(_) => "014576656e742069642030303030303035",
    Key::Task(task_id()) => Key::Task(_) => "025461736b206964203030303030303036",
    Key::Wait(correlation()) => Key::Wait(_) => "03436f7272656c6174696f6e2030303038",
    Key::Operation(operation_id()) => Key::Operation(_) => "044f7065726174696f6e2069642c2033322062797465732c203030303030303137",
    Key::TraceEntry(trace_id()) => Key::TraceEntry(_) => "0554726163652069642030303030303039",
    Key::Subject(subject_id()) => Key::Subject(_) => "065375626a656374206964203030303131",
    Key::Link(link_id()) => Key::Link(_) => "074c696e6b206964203030303030303133",
    Key::Claim(claim_id()) => Key::Claim(_) => "08436c61696d2069642030303030303134",
    Key::SourceCursor(text(SourceId::new, "ci")) => Key::SourceCursor(_) => "09026369",
    Key::Note(note_id()) => Key::Note(_) => "0a4e6f7465206964203030303030303136",
    Key::Spend(scope_id()) => Key::Spend(_) => "0b53636f70652069642030303030303031",
    Key::Connection(text(ConnectionId::new, "intake")) => Key::Connection(_) => "0c06696e74616b65",
});
variants!(connection_state_variants: ConnectionState {
    ConnectionState::Proposed => ConnectionState::Proposed => "00",
    ConnectionState::Admitted => ConnectionState::Admitted => "01",
    ConnectionState::Suspended => ConnectionState::Suspended => "02",
    ConnectionState::Revoked => ConnectionState::Revoked => "03",
});

#[test]
fn kind_codes_are_the_fixed_table() {
    let codes = [
        (RecordKind::Scope, 1),
        (RecordKind::Event, 2),
        (RecordKind::Task, 3),
        (RecordKind::Wait, 4),
        (RecordKind::Operation, 5),
        (RecordKind::TraceEntry, 6),
        (RecordKind::Subject, 7),
        (RecordKind::Link, 8),
        (RecordKind::Claim, 9),
        (RecordKind::SourceCursor, 10),
        (RecordKind::Note, 11),
        (RecordKind::Spend, 12),
        (RecordKind::Connection, 13),
    ];
    assert_eq!(codes.map(|(kind, _)| kind), RecordKind::ALL);
    for (kind, code) in codes {
        assert_eq!(kind.code(), code, "{kind:?}");
    }
}

#[test]
fn key_bytes_of_each_kind() {
    let goldens = [
        (RecordKind::Scope, "53636f70652069642030303030303031"),
        (RecordKind::Event, "4576656e742069642030303030303035"),
        (RecordKind::Task, "5461736b206964203030303030303036"),
        (RecordKind::Wait, "436f7272656c6174696f6e2030303038"),
        (
            RecordKind::Operation,
            "4f7065726174696f6e2069642c2033322062797465732c203030303030303137",
        ),
        (RecordKind::TraceEntry, "54726163652069642030303030303039"),
        (RecordKind::Subject, "5375626a656374206964203030303131"),
        (RecordKind::Link, "4c696e6b206964203030303030303133"),
        (RecordKind::Claim, "436c61696d2069642030303030303134"),
        (RecordKind::SourceCursor, "6369"),
        (RecordKind::Note, "4e6f7465206964203030303030303136"),
        (RecordKind::Spend, "53636f70652069642030303030303031"),
        (RecordKind::Connection, "696e74616b65"),
    ];
    assert_eq!(goldens.map(|(kind, _)| kind), RecordKind::ALL);
    for (kind, golden) in goldens {
        let key = plain(kind).key();
        assert_eq!(key.to_bytes(), hex(golden), "{kind:?}");
        assert_eq!(Key::from_bytes(kind, &hex(golden)), Ok(key));
    }
}

#[test]
fn connection_key_bytes_are_a_label() {
    let kind = RecordKind::Connection;
    let refused = || Err(FormError::NotAKey(kind));
    let longest = "a".repeat(64);
    let over = "a".repeat(65);
    let given: [(&[u8], Result<Key, FormError>); 5] = [
        (
            longest.as_bytes(),
            Ok(Key::Connection(text(ConnectionId::new, &longest))),
        ),
        (b"", refused()),
        (over.as_bytes(), refused()),
        (b"Intake", refused()),
        (b"intake\xff", refused()),
    ];
    for (bytes, expected) in given {
        assert_eq!(Key::from_bytes(kind, bytes), expected, "{bytes:02x?}");
    }
}

#[test]
fn delivery_bytes_golden() {
    assert_eq!(
        delivery("ci", "run-7").to_bytes(),
        hex("02 6369 05 72756e2d37")
    );
    let long = "s".repeat(SourceId::MAX_LEN);
    let bytes = delivery(&long, "k").to_bytes();
    assert_eq!(bytes[..2], [0x80, 0x02], "256 as a two-byte varint");
    assert_eq!(bytes[2..258], *long.as_bytes());
    assert_eq!(bytes[258..], [1, b'k']);
}

/// A text of 127 bytes takes a one-byte length, and texts of 128 and 129 bytes take two, in the source's place
/// and in the key's.
#[test]
fn delivery_bytes_at_the_length_varint_edges() {
    for (len, prefix) in [
        (127, &[0x7f][..]),
        (128, &[0x80, 0x01]),
        (129, &[0x81, 0x01]),
    ] {
        let long = "s".repeat(len);
        let id = delivery(&long, "k");
        let expected = [prefix, long.as_bytes(), &[1, b'k']].concat();
        assert_eq!(id.to_bytes(), expected, "source of {len} bytes");
        assert_eq!(stored(&id), expected, "source of {len} bytes");
        let id = delivery("c", &long);
        let expected = [&[1, b'c'][..], prefix, long.as_bytes()].concat();
        assert_eq!(id.to_bytes(), expected, "key of {len} bytes");
        assert_eq!(stored(&id), expected, "key of {len} bytes");
    }
}

#[test]
fn delivery_bytes_keep_source_and_key_apart() {
    assert_ne!(
        delivery("ab", "c").to_bytes(),
        delivery("a", "bc").to_bytes()
    );
}

const SEEDS: std::ops::Range<u64> = 0..64;

/// A splitmix64 stream: the cases draw every seeded value from it.
struct Draws(u64);

impl Draws {
    fn next(&mut self) -> u64 {
        crate::ports::entropy::split_mix(&mut self.0)
    }

    fn below(&mut self, bound: u64) -> u64 {
        self.next() % bound
    }

    /// Small, middle and large values alike, so varints of every length occur.
    fn number(&mut self) -> u64 {
        let shift = self.below(64);
        self.next() >> shift
    }

    fn bytes<const N: usize>(&mut self) -> [u8; N] {
        core::array::from_fn(|_| self.next() as u8)
    }

    fn pick<T: Copy>(&mut self, from: &[T]) -> T {
        from[self.below(from.len() as u64) as usize]
    }

    fn id<T: Minted>(&mut self) -> T {
        minted(self.bytes())
    }

    fn hash(&mut self) -> ContentHash {
        hash_of_bytes(self.bytes())
    }

    fn label<T>(&mut self, make: impl FnOnce(&str) -> Result<T, crate::records::TextError>) -> T {
        let len = 1 + self.below(12);
        let label: String = (0..len).map(|_| self.pick(b"abcz09_-.") as char).collect();
        text(make, &label)
    }

    /// Up to `max` bytes, at times past 127 so a length takes two bytes, with characters of one to four bytes.
    fn text<T>(
        &mut self,
        max: usize,
        make: impl FnOnce(&str) -> Result<T, crate::records::TextError>,
    ) -> T {
        let drawn = self.chars(
            max,
            &['a', 'Z', ' ', '\n', '\0', '\u{e9}', '\u{20ac}', '\u{1f600}'],
        );
        text(make, &drawn)
    }

    /// A purpose drawn as `text` draws, from characters that `Purpose` keeps, a right-to-left letter and a
    /// combining mark among them, since the shared text draw yields a line feed and a NUL.
    fn purpose(&mut self) -> Purpose {
        let drawn = self.chars(
            Purpose::MAX_LEN,
            &['a', 'Z', ' ', '\u{5d0}', '\u{301}', '\u{20ac}', '\u{1f600}'],
        );
        text(Purpose::new, &drawn)
    }

    /// Up to `max` bytes of characters from `alphabet`, at times past 127 bytes.
    fn chars(&mut self, max: usize, alphabet: &[char]) -> String {
        let goal = if self.below(4) == 0 {
            100 + self.below(200)
        } else {
            1 + self.below(12)
        };
        let mut out = String::new();
        while (out.len() as u64) < goal {
            out.push(self.pick(alphabet));
        }
        while out.len() > max {
            out.pop();
        }
        out
    }

    fn list<T>(&mut self, mut draw: impl FnMut(&mut Self) -> T) -> Vec<T> {
        (0..self.below(4)).map(|_| draw(self)).collect()
    }

    /// A delivery id: the source is drawn before the key.
    fn delivery(&mut self) -> DeliveryId {
        let source = self.text(SourceId::MAX_LEN, SourceId::new);
        DeliveryId::new(source, self.text(DeliveryKey::MAX_LEN, DeliveryKey::new))
    }

    fn evidence(&mut self) -> EvidenceRef {
        match self.below(3) {
            0 => EvidenceRef::Event(self.id()),
            1 => EvidenceRef::Trace(self.id()),
            _ => EvidenceRef::Blob(self.hash()),
        }
    }

    fn key(&mut self) -> Key {
        match self.pick(&RecordKind::ALL) {
            RecordKind::Operation => Key::Operation(OperationId::from_bytes(self.bytes())),
            RecordKind::SourceCursor => {
                Key::SourceCursor(self.text(SourceId::MAX_LEN, SourceId::new))
            }
            RecordKind::Connection => Key::Connection(self.label(ConnectionId::new)),
            kind => minted_key(kind, self.bytes()),
        }
    }
}

/// A record of `kind` drawn from `seed`. Optional field `j` of a kind is set when bit `j` of the seed is 1, for `j`
/// below 6, and a trace entry's seventh option, `outcome`, where the seed holds an odd count of one bits, so over
/// the seeds 0 to 63 each optional field is set in some records and empty in others.
fn seeded(kind: RecordKind, seed: u64) -> Record {
    let mut d = Draws(seed);
    let set = |bit: u32| (seed >> bit) & 1 == 1;
    let (scope, compartment, created) = (d.id(), CompartmentId::of(d.id()), at(d.number()));
    let version = kind.level();
    match kind {
        RecordKind::Scope => {
            let mut authority = Authority::empty();
            for _ in 0..d.below(4) {
                authority = authority.with_read(CompartmentId::of(d.id()));
            }
            for _ in 0..d.below(4) {
                authority =
                    authority.with_publish(d.text(DestinationId::MAX_LEN, DestinationId::new));
            }
            Record::Scope(Scope {
                id: scope,
                parent: set(0).then(|| d.id()),
                goal_version: GoalVersion::new(d.number().max(1)).unwrap(),
                authority,
                budget: Budget::capped_at(Cost::from_billionths(d.number())),
                name: d.label(ScopeName::new),
                aliases: AliasSet::new(d.list(|d| d.text(Alias::MAX_LEN, Alias::new)))
                    .expect("at most three aliases"),
                purpose: set(1).then(|| d.purpose()),
                state: d.pick(&[ScopeState::Active, ScopeState::Archived]),
                paused_at: set(2).then(|| at(d.number())),
                scope,
                compartment,
                created_at: created,
                schema_version: version,
            })
        }
        RecordKind::Event => Record::Event(Event {
            id: d.id(),
            delivery_id: d.delivery(),
            subjects: d.list(Draws::id),
            kind: d.label(EventKind::new),
            payload_hash: d.hash(),
            status: d.pick(&[EventStatus::Pending, EventStatus::Handled]),
            task: set(0).then(|| d.id()),
            correlation_id: set(1).then(|| d.id()),
            scope,
            compartment,
            created_at: created,
            schema_version: version,
            delivered_by: match d.below(3) {
                0 => DeliveredBy::Unrecorded,
                1 => DeliveredBy::Internal,
                _ => DeliveredBy::Connection(d.label(ConnectionId::new)),
            },
        }),
        RecordKind::Task => Record::Task(Task {
            id: d.id(),
            parent_task: set(0).then(|| d.id()),
            serves: if d.below(2) == 0 {
                Serves::Goal
            } else {
                Serves::Finding(d.id())
            },
            lease_holder: set(1).then(|| d.id()),
            fencing_token: FencingToken::new(d.number()).unwrap(),
            state: d.pick(&[
                TaskState::Pending,
                TaskState::Running,
                TaskState::Waiting,
                TaskState::Done,
                TaskState::Cancelled,
            ]),
            lease_expires_at: set(2).then(|| at(d.number())),
            exposed: d.below(2) == 1,
            read_private: d.below(2) == 1,
            woken: d.below(2) == 1,
            grants_since_step: d.number() as u32,
            scope,
            compartment,
            created_at: created,
            schema_version: version,
        }),
        RecordKind::Wait => Record::Wait(Wait {
            correlation_id: d.id(),
            task: d.id(),
            trigger: Trigger::CompletionEvent,
            deadline: at(d.number()),
            cancel_rule: CancelRule::WithTask,
            state: d.pick(&[
                WaitState::Open,
                WaitState::Completed,
                WaitState::TimedOut,
                WaitState::Cancelled,
            ]),
            scope,
            compartment,
            created_at: created,
            schema_version: version,
        }),
        RecordKind::Operation => Record::Operation(Operation {
            id: OperationId::from_bytes(d.bytes()),
            task: d.id(),
            payload_hash: d.hash(),
            receipt: set(0).then(|| d.text(Receipt::MAX_LEN, Receipt::new)),
            state: d.pick(&[
                OperationState::Intended,
                OperationState::Dispatched,
                OperationState::Confirmed,
                OperationState::Failed,
                OperationState::Unknown,
            ]),
            destination: d.text(DestinationId::MAX_LEN, DestinationId::new),
            scope,
            compartment,
            created_at: created,
            schema_version: version,
        }),
        RecordKind::TraceEntry => Record::TraceEntry(TraceEntry {
            id: d.id(),
            task: d.id(),
            run: d.id(),
            kind: d.label(TraceKind::new),
            model_version: set(0).then(|| d.text(ModelVersion::MAX_LEN, ModelVersion::new)),
            instruction_version: set(1)
                .then(|| d.text(InstructionVersion::MAX_LEN, InstructionVersion::new)),
            payload_ref: if d.below(2) == 0 {
                PayloadRef::Stored(d.hash())
            } else {
                PayloadRef::Fetchable {
                    locator: d.text(Locator::MAX_LEN, Locator::new),
                    hash: d.hash(),
                }
            },
            cost: Cost::from_billionths(d.number()),
            scope,
            compartment,
            created_at: created,
            schema_version: version,
            trace: set(2).then(|| d.id()),
            cause: match d.below(3) {
                0 => Cause::Legacy,
                1 => Cause::Unrecorded,
                _ => Cause::By(d.key()),
            },
            inputs: d.list(Draws::key),
            started_at: set(3).then(|| at(d.number())),
            ended_at: set(4).then(|| at(d.number())),
            component: set(5).then(|| {
                Component::new(d.label(ComponentName::new), d.label(ComponentVersion::new))
            }),
            outcome: (seed.count_ones() % 2 == 1).then(|| match d.below(2) {
                0 => Outcome::Completed,
                _ => Outcome::failed(d.pick(&FAULT_CLASSES), d.label(FaultCode::new)),
            }),
        }),
        RecordKind::Subject => Record::Subject(Subject {
            id: d.id(),
            aliases: d.list(|d| d.text(Alias::MAX_LEN, Alias::new)),
            kind: d.label(SubjectKind::new),
            scope,
            compartment,
            created_at: created,
            schema_version: version,
        }),
        RecordKind::Link => Record::Link(Link {
            id: d.id(),
            from: d.id(),
            to: d.id(),
            kind: d.label(LinkKind::new),
            origin: d.pick(&[Origin::Extractor, Origin::Agent, Origin::Owner]),
            evidence: d.list(Draws::evidence),
            checked_commit: set(0).then(|| d.text(CommitId::MAX_LEN, CommitId::new)),
            scope,
            compartment,
            created_at: created,
            schema_version: version,
        }),
        RecordKind::Claim => Record::Claim(Claim {
            id: d.id(),
            subject: d.id(),
            statement: d.text(Statement::MAX_LEN, Statement::new),
            origin_run: d.id(),
            evidence: d.list(Draws::evidence),
            untrusted_origin: d.below(2) == 0,
            state: d.pick(&[
                ClaimState::Claimed,
                ClaimState::Verified,
                ClaimState::Disputed,
            ]),
            scope,
            compartment,
            created_at: created,
            schema_version: version,
        }),
        RecordKind::SourceCursor => Record::SourceCursor(SourceCursor {
            source: d.text(SourceId::MAX_LEN, SourceId::new),
            position: Position::new(d.number()).unwrap_or(Position::START),
            checked_at: set(0).then(|| at(d.number())),
            last_failure: set(1).then(|| {
                let kind = d.pick(&PORT_ERROR_KINDS);
                let detail: String = d.text(Statement::MAX_LEN, Statement::new).as_str().into();
                IntakeFailure::new(at(d.number()), PortError::new(kind, &detail))
            }),
            stale_after_ms: d.number(),
            pending_after_ms: d.number(),
            pending_alert_at: set(2).then(|| at(d.number())),
            scope,
            compartment,
            created_at: created,
            schema_version: version,
        }),
        RecordKind::Note => Record::Note(Note {
            id: d.id(),
            subjects: d.list(Draws::id),
            sources: d.list(Draws::key),
            body: d.hash(),
            scope,
            compartment,
            created_at: created,
            schema_version: version,
        }),
        RecordKind::Spend => Record::Spend(Spend {
            settled: Cost::from_billionths(d.number()),
            holds: d.list(|d| Hold {
                correlation: d.id(),
                amount: Cost::from_billionths(d.number()),
                reserved_at: at(d.number()),
                call: (d.below(2) == 1).then(|| (d.id(), d.number())),
            }),
            scope,
            compartment,
            created_at: created,
            schema_version: version,
        }),
        RecordKind::Connection => Record::Connection(Connection {
            id: d.label(ConnectionId::new),
            connector: d.label(ConnectorName::new),
            connector_version: d.label(ConnectorVersion::new),
            manifest: d.hash(),
            definition: set(0).then(|| d.hash()),
            credentials: d.list(|d| d.label(CredentialRef::new)),
            state: d.pick(&[
                ConnectionState::Proposed,
                ConnectionState::Admitted,
                ConnectionState::Suspended,
                ConnectionState::Revoked,
            ]),
            scope,
            compartment,
            created_at: created,
            schema_version: version,
        }),
    }
}

/// Whether each optional field of `record` is set, and the length of each list, in field order, with an
/// `Authority`'s two sets and an `AliasSet` counted as lists. Each pattern
/// names every field, so a field added to a record fails the build here until it is listed as an option, a
/// list or neither.
fn shape(record: &Record) -> (Vec<bool>, Vec<usize>) {
    match record {
        Record::Scope(Scope {
            id: _,
            parent,
            goal_version: _,
            authority,
            budget: _,
            name: _,
            aliases,
            purpose,
            state: _,
            paused_at,
            scope: _,
            compartment: _,
            created_at: _,
            schema_version: _,
        }) => {
            let (read, publish): (Vec<CompartmentId>, Vec<DestinationId>) =
                whole(&stored(authority)).expect("an authority's sets read back as two lists");
            (
                vec![parent.is_some(), purpose.is_some(), paused_at.is_some()],
                vec![read.len(), publish.len(), aliases.iter().count()],
            )
        }
        Record::Event(Event {
            id: _,
            delivery_id: _,
            subjects,
            kind: _,
            payload_hash: _,
            status: _,
            task,
            correlation_id,
            scope: _,
            compartment: _,
            created_at: _,
            schema_version: _,
            delivered_by: _,
        }) => (
            vec![task.is_some(), correlation_id.is_some()],
            vec![subjects.len()],
        ),
        Record::Task(Task {
            id: _,
            parent_task,
            serves: _,
            lease_holder,
            fencing_token: _,
            state: _,
            lease_expires_at,
            exposed: _,
            read_private: _,
            woken: _,
            grants_since_step: _,
            scope: _,
            compartment: _,
            created_at: _,
            schema_version: _,
        }) => (
            vec![
                parent_task.is_some(),
                lease_holder.is_some(),
                lease_expires_at.is_some(),
            ],
            vec![],
        ),
        Record::Wait(Wait {
            correlation_id: _,
            task: _,
            trigger: _,
            deadline: _,
            cancel_rule: _,
            state: _,
            scope: _,
            compartment: _,
            created_at: _,
            schema_version: _,
        }) => (vec![], vec![]),
        Record::Operation(Operation {
            id: _,
            task: _,
            payload_hash: _,
            receipt,
            state: _,
            destination: _,
            scope: _,
            compartment: _,
            created_at: _,
            schema_version: _,
        }) => (vec![receipt.is_some()], vec![]),
        Record::TraceEntry(TraceEntry {
            id: _,
            task: _,
            run: _,
            kind: _,
            model_version,
            instruction_version,
            payload_ref: _,
            cost: _,
            scope: _,
            compartment: _,
            created_at: _,
            schema_version: _,
            trace,
            cause: _,
            inputs,
            started_at,
            ended_at,
            component,
            outcome,
        }) => (
            vec![
                model_version.is_some(),
                instruction_version.is_some(),
                trace.is_some(),
                started_at.is_some(),
                ended_at.is_some(),
                component.is_some(),
                outcome.is_some(),
            ],
            vec![inputs.len()],
        ),
        Record::Subject(Subject {
            id: _,
            aliases,
            kind: _,
            scope: _,
            compartment: _,
            created_at: _,
            schema_version: _,
        }) => (vec![], vec![aliases.len()]),
        Record::Link(Link {
            id: _,
            from: _,
            to: _,
            kind: _,
            origin: _,
            evidence,
            checked_commit,
            scope: _,
            compartment: _,
            created_at: _,
            schema_version: _,
        }) => (vec![checked_commit.is_some()], vec![evidence.len()]),
        Record::Claim(Claim {
            id: _,
            subject: _,
            statement: _,
            origin_run: _,
            evidence,
            untrusted_origin: _,
            state: _,
            scope: _,
            compartment: _,
            created_at: _,
            schema_version: _,
        }) => (vec![], vec![evidence.len()]),
        Record::SourceCursor(SourceCursor {
            source: _,
            position: _,
            checked_at,
            last_failure,
            stale_after_ms: _,
            pending_after_ms: _,
            pending_alert_at,
            scope: _,
            compartment: _,
            created_at: _,
            schema_version: _,
        }) => (
            vec![
                checked_at.is_some(),
                last_failure.is_some(),
                pending_alert_at.is_some(),
            ],
            vec![],
        ),
        Record::Note(Note {
            id: _,
            subjects,
            sources,
            body: _,
            scope: _,
            compartment: _,
            created_at: _,
            schema_version: _,
        }) => (vec![], vec![subjects.len(), sources.len()]),
        Record::Spend(Spend {
            settled: _,
            holds,
            scope: _,
            compartment: _,
            created_at: _,
            schema_version: _,
        }) => {
            let linked = holds.iter().any(|hold| hold.call.is_some());
            (vec![linked], vec![holds.len()])
        }
        Record::Connection(Connection {
            id: _,
            connector: _,
            connector_version: _,
            manifest: _,
            definition,
            credentials,
            state: _,
            scope: _,
            compartment: _,
            created_at: _,
            schema_version: _,
        }) => (vec![definition.is_some()], vec![credentials.len()]),
    }
}

#[test]
fn seeded_records_round_trip() {
    for kind in RecordKind::ALL {
        let mut seen = vec![];
        for seed in SEEDS {
            naming(&format!("{kind:?} seed {seed}"), || {
                let record = seeded(kind, seed);
                let bytes = encode(&record).expect("a seeded record encodes");
                assert_eq!(encode(&record), Ok(bytes.clone()));
                assert_eq!(decode(kind, &bytes), Ok(record.clone()));
                seen.push(shape(&record).0);
            });
        }
        for field in 0..seen[0].len() {
            let set = seen.iter().filter(|options| options[field]).count();
            assert!(
                0 < set && set < seen.len(),
                "{kind:?} field {field} is set in {set} records"
            );
        }
    }
}

fn lowered(kind: RecordKind, current: &[u8]) -> Vec<u8> {
    let fill = trailing_fill(kind);
    let end = current.len() - fill.len();
    assert_eq!(current[end..], fill, "{kind:?} ends in the fill's bytes");
    let level = if kind == RecordKind::Spend { 3 } else { 2 };
    assert_eq!(
        (current[0], current[end - 1]),
        (level, level),
        "{kind:?} holds its level as tag and version"
    );
    let mut fields = current[1..end - 1].to_vec();
    if kind == RecordKind::Spend {
        fields = refilled(&fields, &[0], &[]);
    }
    [&[1][..], &fields, &[1]].concat()
}

#[test]
fn seeded_level_1_bodies_read_through_the_fill() {
    for (kind, _, golden) in LEVEL_1_GOLDENS {
        let body = hex(golden);
        assert_eq!(lowered(kind, &raised(kind, &body)), body, "{kind:?}");
    }
    for kind in [RecordKind::Event, RecordKind::TraceEntry, RecordKind::Spend] {
        let (mut costs, mut times, mut longest) = (0, 0, 0);
        for seed in SEEDS {
            naming(&format!("{kind:?} seed {seed}"), || {
                let record = with_fill(seeded(kind, seed));
                let current = encode(&record).expect("a seeded record with the fill encodes");
                let level_1 = lowered(kind, &current);
                assert_eq!(decode(kind, &level_1).as_ref(), Ok(&record));
                assert_eq!(raised(kind, &level_1), current);
                match &record {
                    Record::Event(event) => {
                        times += usize::from(event.created_at.as_millis() > u64::from(u32::MAX));
                        longest = longest.max(event.subjects.len());
                    }
                    Record::TraceEntry(entry) => {
                        costs += usize::from(entry.cost.billionths() > u64::from(u32::MAX));
                        times += usize::from(entry.created_at.as_millis() > u64::from(u32::MAX));
                    }
                    Record::Spend(spend) => {
                        let wide = |hold: &&Hold| hold.amount.billionths() > u64::from(u32::MAX);
                        costs += spend.holds.iter().filter(wide).count();
                        times += usize::from(spend.created_at.as_millis() > u64::from(u32::MAX));
                        longest = longest.max(spend.holds.len());
                    }
                    other => unreachable!("{:?} is seeded as its own kind", other.kind()),
                }
            });
        }
        assert!(times >= 1, "{kind:?}: a time past 32 bits at {times} seeds");
        if kind != RecordKind::TraceEntry {
            assert!(longest >= 3, "{kind:?}: the longest list holds {longest}");
        }
        if kind != RecordKind::Event {
            assert!(costs >= 1, "{kind:?}: {costs} costs past 32 bits");
        }
    }
}

#[test]
fn an_authority_s_sets_sort_by_their_members_bytes() {
    let mut second = [0; 16];
    second[15] = 2;
    let mut third = [0; 16];
    third[0] = 1;
    let mut fourth = third;
    fourth[15] = 1;
    let mut fifth = [0xff; 16];
    fifth[0] = 0x7f;
    let mut sixth = [0; 16];
    sixth[0] = 0x80;
    let ids = [[0; 16], second, third, fourth, fifth, sixth, [0xff; 16]];
    let texts = [
        " a",
        "B",
        "Z",
        "a",
        "aa",
        "d10",
        "d9",
        "\u{e9}",
        "\u{ffff}",
        "\u{1f600}",
    ];
    assert!(ids.is_sorted() && texts.map(str::as_bytes).is_sorted());
    let mut expected = vec![7];
    expected.extend(ids.concat());
    expected.push(10);
    for text_of in texts {
        expected.push(u8::try_from(text_of.len()).expect("a short text"));
        expected.extend(text_of.as_bytes());
    }
    let compartments = ids.map(|id| CompartmentId::of(ScopeId::from_bytes(id)));
    let destinations = texts.map(|text_of| text(DestinationId::new, text_of));
    let mut ascending = Authority::empty();
    let mut descending = Authority::empty();
    for compartment in compartments {
        ascending = ascending.with_read(compartment);
    }
    for destination in destinations.iter().cloned() {
        ascending = ascending.with_publish(destination);
    }
    for destination in destinations.iter().rev().cloned() {
        descending = descending.with_publish(destination);
    }
    for compartment in compartments.into_iter().rev() {
        descending = descending.with_read(compartment);
    }
    assert_eq!(stored(&ascending), expected);
    assert_eq!(stored(&descending), expected);
    assert_eq!(whole::<Authority>(&expected), Ok(ascending));
}

#[test]
fn an_authority_of_128_members_is_stored_whole_in_sorted_order() {
    let compartments: Vec<CompartmentId> = (0..128u8)
        .map(|n| CompartmentId::of(ScopeId::from_bytes([n; 16])))
        .collect();
    let destinations: Vec<DestinationId> = (0..128)
        .map(|n| text(DestinationId::new, &format!("destination {n:03}")))
        .collect();
    let mut authority = Authority::empty();
    for (compartment, destination) in compartments.iter().zip(&destinations).rev() {
        authority = authority
            .with_read(*compartment)
            .with_publish(destination.clone());
    }
    let Record::Scope(mut scope) = plain(RecordKind::Scope) else {
        unreachable!("plain(Scope) is a scope");
    };
    scope.authority = authority;
    let scope = Record::Scope(scope);
    let body = encode(&scope).expect("a scope at the level encodes");
    let sets = [stored(&compartments), stored(&destinations)].concat();
    assert_eq!(sets[..2], [0x80, 0x01], "128 as a two-byte count");
    assert!(holds(&body, &sets), "the body holds both sets whole");
    assert_eq!(decode(RecordKind::Scope, &body), Ok(scope));
}

#[test]
fn a_set_out_of_order_at_the_end_of_a_long_body_is_not_canonical() {
    let members: u128 = 65_000;
    let mut authority = Authority::empty();
    for n in 0..members {
        authority = authority.with_read(CompartmentId::of(ScopeId::from_bytes(n.to_be_bytes())));
    }
    let Record::Scope(mut scope) = plain(RecordKind::Scope) else {
        unreachable!("plain(Scope) is a scope");
    };
    scope.authority = authority;
    let scope = Record::Scope(scope);
    let body = encode(&scope).expect("a scope under the bound encodes");
    assert!(body.len() > 1_000_000 && body.len() <= super::MAX_BODY_LEN);
    let (last, before) = ((members - 1).to_be_bytes(), (members - 2).to_be_bytes());
    let in_order = [before, last].concat();
    let at = body
        .windows(in_order.len())
        .rposition(|window| window == in_order)
        .expect("the body holds the set's last two members");
    assert!(at > 1_000_000, "the last two members stand at {at}");
    let mut swapped = body.clone();
    swapped[at..at + 32].copy_from_slice(&[last, before].concat());
    assert_eq!(swapped.len(), body.len());
    assert_eq!(
        decode(RecordKind::Scope, &swapped),
        Err(FormError::NotCanonical)
    );
    assert_eq!(decode(RecordKind::Scope, &body), Ok(scope));
}

#[test]
fn ids_and_hashes_of_one_repeated_byte_keep_their_bytes() {
    for fill in [0x00, 0xff] {
        macro_rules! ids {
            ($($name:ident),+) => {$(
                let id: $name = minted([fill; 16]);
                assert_eq!(stored(&id), [fill; 16], "{} of {fill:#04x}", stringify!($name));
            )+};
        }
        ids!(
            ScopeId,
            EventId,
            TaskId,
            RunId,
            TraceId,
            SubjectId,
            LinkId,
            ClaimId,
            CorrelationId,
            WorkerId,
            NoteId
        );
        assert_eq!(stored(&hash_of_bytes([fill; 32])), [fill; 32]);
        let operation = OperationId::from_bytes([fill; 32]);
        assert_eq!(whole::<OperationId>(&[fill; 32]), Ok(operation));
        assert_eq!(stored(&operation), [fill; 32]);
        for kind in RecordKind::ALL {
            let (raw, key) = match kind {
                RecordKind::SourceCursor | RecordKind::Connection => continue,
                RecordKind::Operation => (vec![fill; 32], Key::Operation(operation)),
                _ => (vec![fill; 16], minted_key(kind, [fill; 16])),
            };
            assert_eq!(Key::from_bytes(kind, &raw).as_ref(), Ok(&key), "{kind:?}");
            assert_eq!(key.to_bytes(), raw, "{kind:?}");
        }
    }
}

#[test]
fn an_option_holding_zero_bytes_stays_set() {
    let zero = at(0);
    let mut checked = 0;
    for kind in RecordKind::ALL {
        let mut record = plain(kind);
        match &mut record {
            // A purpose holds no zero byte, so the scope's purpose is one space.
            Record::Scope(scope) => {
                scope.parent = Some(ScopeId::from_bytes([0; 16]));
                scope.purpose = Some(text(Purpose::new, " "));
                scope.paused_at = Some(zero);
            }
            Record::Event(event) => {
                event.task = Some(TaskId::from_bytes([0; 16]));
                event.correlation_id = Some(CorrelationId::from_bytes([0; 16]));
            }
            Record::Task(task) => {
                task.parent_task = Some(TaskId::from_bytes([0; 16]));
                task.lease_holder = Some(WorkerId::from_bytes([0; 16]));
                task.lease_expires_at = Some(zero);
            }
            Record::SourceCursor(cursor) => {
                cursor.checked_at = Some(zero);
                let failure = PortError::new(PortErrorKind::Unavailable, "");
                cursor.last_failure = Some(IntakeFailure::new(zero, failure));
                cursor.pending_alert_at = Some(zero);
            }
            Record::TraceEntry(entry) => {
                entry.model_version = Some(text(ModelVersion::new, "m"));
                entry.instruction_version = Some(text(InstructionVersion::new, "i"));
                entry.trace = Some(TraceId::from_bytes([0; 16]));
                entry.started_at = Some(zero);
                entry.ended_at = Some(zero);
                entry.component = Some(Component::new(
                    text(ComponentName::new, "c"),
                    text(ComponentVersion::new, "0"),
                ));
                entry.outcome = Some(Outcome::Completed);
            }
            Record::Connection(connection) => {
                connection.definition = Some(hash_of_bytes([0; 32]));
            }
            Record::Spend(spend) => {
                spend.holds = vec![Hold {
                    call: Some((RunId::from_bytes([0; 16]), 0)),
                    ..Hold::new(correlation(), Cost::from_billionths(0), zero)
                }];
            }
            // A nonempty text contributes a nonzero length prefix to the optional field's encoding.
            Record::Wait(_)
            | Record::Operation(_)
            | Record::Subject(_)
            | Record::Link(_)
            | Record::Claim(_)
            | Record::Note(_) => continue,
        }
        let (options, _) = shape(&record);
        assert!(options.iter().all(|set| *set), "{kind:?}");
        let body = encode(&record).expect("a record at the level encodes");
        assert_eq!(decode(kind, &body), Ok(record), "{kind:?}");
        checked += options.len();
    }
    assert_eq!(
        checked,
        11 + 7 + 1 + 1,
        "the ten optional ids, times and failures, a purpose of one space, the seven options of a trace \
         entry, a connection's definition and a hold's call"
    );
}

#[test]
fn authority_encodes_in_sorted_order() {
    let (first, second, third) = (
        compartment(),
        other_compartment(),
        CompartmentId::of(scope_id()),
    );
    let mail = text(DestinationId::new, "mail");
    let forward = Authority::empty()
        .with_read(first)
        .with_read(second)
        .with_read(third)
        .with_publish(mail.clone())
        .with_publish(tracker());
    let backward = Authority::empty()
        .with_publish(tracker())
        .with_read(third)
        .with_publish(mail)
        .with_read(second)
        .with_read(first);
    let bytes = stored(&forward);
    assert_eq!(stored(&backward), bytes);
    assert_eq!(whole::<Authority>(&bytes), Ok(backward));
}

fn golden_bodies() -> impl Iterator<Item = (RecordKind, Vec<u8>)> {
    GOLDENS.iter().map(|&(kind, _, golden)| (kind, hex(golden)))
}

/// `bytes` with the byte at `at` replaced by `with`.
fn replaced(bytes: &[u8], at: usize, with: &[u8]) -> Vec<u8> {
    [&bytes[..at], with, &bytes[at + 1..]].concat()
}

#[test]
fn a_tag_of_zero_is_refused() {
    for kind in RecordKind::ALL {
        for bytes in [&[0][..], &[0, 0xff], &[0, 2, 3]] {
            assert_eq!(decode(kind, bytes), Err(FormError::ZeroTag), "{kind:?}");
        }
    }
    for (kind, body) in every_body() {
        assert_eq!(
            decode(kind, &replaced(&body, 0, &[0])),
            Err(FormError::ZeroTag)
        );
    }
}

#[test]
fn a_tag_above_the_level_is_newer_than_the_reader() {
    for kind in RecordKind::ALL {
        let reader = kind.level().get();
        let above = u8::try_from(reader + 1).expect("a one-byte tag");
        for bytes in [&[above][..], &[above, 0xff], &[above, 0, 0]] {
            let newer = decode(kind, bytes);
            let refused = FormError::NewerThanReader {
                kind,
                stored: reader + 1,
                reader,
            };
            assert_eq!(newer, Err(refused), "the tag is read before the body");
        }
        if reader >= 2 {
            let own = above - 1;
            for bytes in [&[own][..], &[own, 0xff], &[own, 0, 0]] {
                let cut = decode(kind, bytes);
                assert_eq!(cut, Err(FormError::Truncated), "{kind:?} {bytes:02x?}");
            }
        }
    }
    for (kind, body) in every_body() {
        let reader = kind.level().get();
        for version in [reader + 1, 128, u64::MAX] {
            let newer = decode(kind, &replaced(&body, 0, &stored(&version)));
            assert_eq!(
                newer,
                Err(FormError::NewerThanReader {
                    kind,
                    stored: version,
                    reader
                }),
                "{kind:?}"
            );
        }
    }
}

fn behind_version(record: &Record) -> Vec<u8> {
    match record {
        Record::Event(event) => stored(&event.delivered_by),
        Record::TraceEntry(entry) => stored(&(
            &entry.trace,
            &entry.cause,
            &entry.inputs,
            &entry.started_at,
            &entry.ended_at,
            &entry.component,
            &entry.outcome,
        )),
        _ => Vec::new(),
    }
}

fn tagged_bodies() -> impl Iterator<Item = (RecordKind, u64, usize, Vec<u8>)> {
    let current = golden_bodies().map(|(kind, body)| {
        let record = decode(kind, &body).expect("a golden decodes");
        let at = body.len() - behind_version(&record).len() - 1;
        (kind, kind.level().get(), at, body)
    });
    let frozen = level_1_bodies().map(|(kind, body)| (kind, 1, body.len() - 1, body));
    current.chain(frozen).inspect(|(kind, tag, at, body)| {
        assert_eq!(
            u64::from(body[*at]),
            *tag,
            "schema_version stands at byte {at} of the {kind:?} golden"
        );
    })
}

#[test]
fn a_tag_unequal_to_the_body_version_is_refused() {
    for (kind, tag, at, body) in tagged_bodies() {
        let others = [1, 2, 3].into_iter().filter(|version| *version != tag);
        for version in others.chain([300, 1 << 32, tag | 1 << 32, u64::MAX]) {
            let unequal = decode(kind, &replaced(&body, at, &stored(&version)));
            assert_eq!(
                unequal,
                Err(FormError::TagMismatch {
                    kind,
                    tag,
                    body: version
                }),
                "{kind:?} at version {version}"
            );
        }
        assert_eq!(
            decode(kind, &replaced(&body, at, &[0])),
            Err(FormError::InvalidValue)
        );
    }
}

/// At each varint width boundary, 2^(7n) - 1 and 2^(7n), `decode` returns `NewerThanReader` for the shortest
/// varint of a tag greater than `SchemaVersion::INITIAL`, and `NotCanonical` for a one-byte-padded encoding
/// when the shortest varint uses fewer than 10 bytes.
#[test]
fn a_newer_tag_is_judged_by_its_own_width() {
    let reader = SchemaVersion::INITIAL.get();
    let kind = RecordKind::Task;
    let edges = (1..=9).flat_map(|n| [(1u64 << (7 * n)) - 1, 1 << (7 * n)]);
    for tag in edges.chain([u64::MAX]) {
        let shortest = stored(&tag);
        assert_eq!(
            decode(kind, &shortest),
            Err(FormError::NewerThanReader {
                kind,
                stored: tag,
                reader
            }),
            "{tag:#x}"
        );
        if shortest.len() < 10 {
            let mut padded = shortest.clone();
            *padded.last_mut().expect("a varint has a byte") |= 0x80;
            padded.push(0);
            assert_eq!(whole::<u64>(&padded), Ok(tag), "{tag:#x} padded");
            assert_eq!(
                decode(kind, &padded),
                Err(FormError::NotCanonical),
                "{tag:#x} padded"
            );
        }
    }
}

#[test]
fn one_trailing_byte_is_refused() {
    for (kind, body) in every_body() {
        for trailing in [0, 1, 0xff] {
            let longer = [&body[..], &[trailing]].concat();
            assert_eq!(
                decode(kind, &longer),
                Err(FormError::TrailingBytes),
                "{kind:?}"
            );
        }
    }
}

#[test]
fn every_proper_prefix_is_truncated() {
    for (kind, body) in golden_bodies() {
        for len in 0..body.len() {
            assert_eq!(
                decode(kind, &body[..len]),
                Err(FormError::Truncated),
                "{kind:?} {len}"
            );
        }
    }
}

#[test]
fn encode_refuses_a_record_off_the_level() {
    for kind in RecordKind::ALL {
        let level = kind.level().get();
        let below = 1..level;
        for version in below.chain([level + 1, level + 2, u64::MAX]) {
            let mut record = plain(kind);
            let schema_version = SchemaVersion::new(version).unwrap();
            match &mut record {
                Record::Scope(r) => r.schema_version = schema_version,
                Record::Event(r) => r.schema_version = schema_version,
                Record::Task(r) => r.schema_version = schema_version,
                Record::Wait(r) => r.schema_version = schema_version,
                Record::Operation(r) => r.schema_version = schema_version,
                Record::TraceEntry(r) => r.schema_version = schema_version,
                Record::Subject(r) => r.schema_version = schema_version,
                Record::Link(r) => r.schema_version = schema_version,
                Record::Claim(r) => r.schema_version = schema_version,
                Record::SourceCursor(r) => r.schema_version = schema_version,
                Record::Note(r) => r.schema_version = schema_version,
                Record::Spend(r) => r.schema_version = schema_version,
                Record::Connection(r) => r.schema_version = schema_version,
            }
            assert_eq!(
                encode(&record),
                Err(FormError::NotCurrent { kind, version })
            );
        }
    }
    assert_eq!(
        RecordKind::ALL.map(|kind| kind.level().get()),
        [1, 2, 1, 1, 1, 2, 1, 1, 1, 1, 1, 3, 1]
    );
}

#[test]
fn the_form_level_is_the_highest_level_of_a_kind() {
    let levels = RecordKind::ALL.map(|kind| kind.level().get());
    assert_eq!(levels.into_iter().max(), Some(FORM_LEVEL.get()));
    assert_eq!(FORM_LEVEL.get(), 3);
}

fn stored<T: serde::Serialize + ?Sized>(value: &T) -> Vec<u8> {
    postcard::to_allocvec(value).unwrap()
}

#[test]
fn each_text_type_refuses_an_invalid_value_beside_one_at_its_bound() {
    macro_rules! bounded {
        ($($name:ident),+) => {$(
            let row = stringify!($name);
            let longest = "x".repeat($name::MAX_LEN);
            let kept = text_of_row(row, $name::new, &longest);
            assert_eq!(whole::<$name>(&stored(&longest)), Ok(kept.clone()), "{row}");
            assert_eq!(stored(&kept), stored(&longest), "{row}");
            for refused in [String::new(), "x".repeat($name::MAX_LEN + 1)] {
                assert_eq!(whole::<$name>(&stored(&refused)), Err(FormError::InvalidValue), "{row}");
            }
        )+};
    }
    macro_rules! labels {
        ($($name:ident),+) => {$(
            bounded!($name);
            for refused in ["Finding", "a b", "caf\u{e9}"] {
                let read = whole::<$name>(&stored(refused));
                assert_eq!(read, Err(FormError::InvalidValue), "{} {refused:?}", stringify!($name));
            }
        )+};
    }
    // The bound counts bytes: a text of two-byte characters at the bound is kept, and one byte more is refused.
    macro_rules! opaque {
        ($($name:ident),+) => {$(
            bounded!($name);
            let row = stringify!($name);
            assert_eq!($name::MAX_LEN % 2, 0, "two-byte characters fill the bound of {row}");
            let at_bound = "\u{e9}".repeat($name::MAX_LEN / 2);
            assert_eq!(at_bound.len(), $name::MAX_LEN, "{row}");
            let kept = text_of_row(row, $name::new, &at_bound);
            assert_eq!(whole::<$name>(&stored(&at_bound)), Ok(kept), "{row}");
            let over = format!("{at_bound}x");
            assert_eq!(whole::<$name>(&stored(&over)), Err(FormError::InvalidValue), "{row}");
            // The `x` prefix puts byte `MAX_LEN` of the text inside a character.
            let across = format!("x{at_bound}");
            assert!(!across.is_char_boundary($name::MAX_LEN), "{row}");
            assert_eq!(whole::<$name>(&stored(&across)), Err(FormError::InvalidValue), "{row}");
        )+};
    }
    labels!(
        EventKind,
        TraceKind,
        SubjectKind,
        LinkKind,
        EffectKind,
        ScopeName,
        ComponentName,
        ComponentVersion,
        FaultCode,
        ConnectionId
    );
    opaque!(
        SourceId,
        DeliveryKey,
        DestinationId,
        ModelVersion,
        InstructionVersion
    );
    opaque!(CommitId, Alias, Receipt, Locator, Statement, Purpose);
}

#[test]
fn the_bounds_of_stored_texts_are_the_level_1_bounds() {
    let bounds = [
        ("EventKind", EventKind::MAX_LEN, 64),
        ("TraceKind", TraceKind::MAX_LEN, 64),
        ("SubjectKind", SubjectKind::MAX_LEN, 64),
        ("LinkKind", LinkKind::MAX_LEN, 64),
        ("EffectKind", EffectKind::MAX_LEN, 64),
        ("ScopeName", ScopeName::MAX_LEN, 64),
        ("SourceId", SourceId::MAX_LEN, 256),
        ("DeliveryKey", DeliveryKey::MAX_LEN, 256),
        ("DestinationId", DestinationId::MAX_LEN, 256),
        ("ModelVersion", ModelVersion::MAX_LEN, 256),
        ("InstructionVersion", InstructionVersion::MAX_LEN, 256),
        ("CommitId", CommitId::MAX_LEN, 256),
        ("Alias", Alias::MAX_LEN, 256),
        ("Receipt", Receipt::MAX_LEN, 1024),
        ("Locator", Locator::MAX_LEN, 2048),
        ("Statement", Statement::MAX_LEN, 4096),
        ("Purpose", Purpose::MAX_LEN, 256),
        ("PortError detail", PortError::MAX_DETAIL_LEN, 1024),
    ];
    for (name, bound, level_1) in bounds {
        assert_eq!(bound, level_1, "{name}");
    }
}

#[test]
fn each_label_type_reads_its_39_bytes_and_refuses_every_other_ascii_byte() {
    let allowed = "abcdefghijklmnopqrstuvwxyz0123456789_-.";
    assert_eq!(allowed.len(), 39);
    macro_rules! labels {
        ($($name:ident),+) => {$(
            let row = stringify!($name);
            let whole_set = text_of_row(row, $name::new, allowed);
            assert_eq!(whole::<$name>(&stored(allowed)), Ok(whole_set.clone()), "{row}");
            assert_eq!(stored(&whole_set), stored(allowed), "{row}");
            for byte in 0..=127u8 {
                let label = format!("a{}a", char::from(byte));
                let read = whole::<$name>(&stored(label.as_str()));
                if allowed.as_bytes().contains(&byte) {
                    assert_eq!(read.as_ref().map($name::as_str), Ok(label.as_str()), "{row} {label:?}");
                } else {
                    assert_eq!(read, Err(FormError::InvalidValue), "{row} {label:?}");
                }
            }
        )+};
    }
    labels!(
        EventKind,
        TraceKind,
        SubjectKind,
        LinkKind,
        EffectKind,
        ScopeName,
        ComponentName,
        ComponentVersion,
        FaultCode,
        ConnectionId,
        ConnectorName,
        ConnectorVersion,
        CredentialRef
    );
}

/// Each public conversion that a decode runs returns its own error, which the stored form reports as
/// `InvalidValue`.
#[test]
fn each_conversion_returns_its_own_error() {
    use crate::port_error::DetailTooLong;
    use crate::records::{CounterError, TextError};
    assert_eq!(EventKind::try_from(String::new()), Err(TextError::Empty));
    let long_label = "a".repeat(EventKind::MAX_LEN + 1);
    assert_eq!(EventKind::try_from(long_label), Err(TextError::TooLong));
    assert_eq!(
        EventKind::try_from("Finding".to_owned()),
        Err(TextError::BadLabelByte)
    );
    let longest_label = "a".repeat(EventKind::MAX_LEN);
    assert_eq!(
        EventKind::try_from(longest_label.clone()).map(|kind| kind.as_str().len()),
        Ok(longest_label.len())
    );
    assert_eq!(SourceId::try_from(String::new()), Err(TextError::Empty));
    let long_source = "s".repeat(SourceId::MAX_LEN + 1);
    assert_eq!(SourceId::try_from(long_source), Err(TextError::TooLong));
    let longest_source = "s".repeat(SourceId::MAX_LEN);
    assert_eq!(
        SourceId::try_from(longest_source.clone()),
        Ok(text(SourceId::new, &longest_source))
    );
    assert_eq!(SchemaVersion::try_from(0), Err(CounterError));
    assert_eq!(SchemaVersion::try_from(1), Ok(SchemaVersion::INITIAL));
    assert_eq!(GoalVersion::try_from(0), Err(CounterError));
    assert_eq!(GoalVersion::try_from(1), Ok(GoalVersion::INITIAL));
    assert_eq!(FencingToken::try_from(0), Ok(FencingToken::INITIAL));
    let kind = PortErrorKind::Refused;
    let longest = "d".repeat(PortError::MAX_DETAIL_LEN);
    assert_eq!(
        PortError::try_from((kind, longest.clone())),
        Ok(PortError::new(kind, &longest))
    );
    assert_eq!(
        PortError::try_from((kind, format!("{longest}d"))),
        Err(DetailTooLong)
    );
    assert_eq!(
        CounterError.to_string(),
        "the number is below the counter's initial value"
    );
    assert_eq!(
        DetailTooLong.to_string(),
        "the detail is longer than its bound"
    );
}

/// A `PortError` reads back in a format that tells a struct from a tuple, so its decode takes the shape its
/// encode writes: a struct with the fields `kind` and `detail`.
#[test]
fn a_port_error_reads_the_shape_it_writes() {
    let error = PortError::new(PortErrorKind::OutcomeUnknown, "lost");
    let json = serde_json::to_string(&error).expect("a port error writes as JSON");
    assert_eq!(json, r#"{"kind":"OutcomeUnknown","detail":"lost"}"#);
    let read: PortError = serde_json::from_str(&json).expect("a port error reads its own JSON");
    assert_eq!(read, error);
    let failure = IntakeFailure::new(at(401), error);
    let json = serde_json::to_string(&failure).expect("a failure writes as JSON");
    let read: IntakeFailure = serde_json::from_str(&json).expect("a failure reads its own JSON");
    assert_eq!(read, failure);
    let over = format!(
        r#"{{"kind":"Refused","detail":"{}"}}"#,
        "d".repeat(PortError::MAX_DETAIL_LEN + 1)
    );
    assert!(serde_json::from_str::<PortError>(&over).is_err());
}

#[test]
fn each_counter_refuses_a_value_below_its_start() {
    assert_eq!(whole::<SchemaVersion>(&[1]), Ok(SchemaVersion::INITIAL));
    assert_eq!(whole::<SchemaVersion>(&[0]), Err(FormError::InvalidValue));
    assert_eq!(whole::<GoalVersion>(&[1]), Ok(GoalVersion::INITIAL));
    assert_eq!(whole::<GoalVersion>(&[0]), Err(FormError::InvalidValue));
    assert_eq!(whole::<FencingToken>(&[0]), Ok(FencingToken::INITIAL));
    let largest = stored(&u64::MAX);
    assert_eq!(
        whole::<GoalVersion>(&largest).map(GoalVersion::get),
        Ok(u64::MAX)
    );
    assert_eq!(
        whole::<SchemaVersion>(&largest).map(SchemaVersion::get),
        Ok(u64::MAX)
    );
    assert_eq!(
        whole::<FencingToken>(&largest).map(FencingToken::get),
        Ok(u64::MAX)
    );
}

#[test]
fn a_stored_position_of_zero_is_the_start() {
    assert_eq!(whole::<Position>(&[0]), Ok(Position::START));
    assert_eq!(whole::<Position>(&[9]), Ok(Position::new(9).unwrap()));
    assert_eq!(
        whole::<Position>(&stored(&u64::MAX)),
        Ok(Position::new(u64::MAX).unwrap())
    );
}

#[test]
fn a_port_error_refuses_a_detail_over_its_bound() {
    for kind in PORT_ERROR_KINDS {
        let longest = "\u{e9}".repeat(PortError::MAX_DETAIL_LEN / 2);
        let at_bound = whole::<PortError>(&stored(&(kind, &longest)));
        assert_eq!(at_bound, Ok(PortError::new(kind, &longest)));
        assert_eq!(
            stored(&PortError::new(kind, &longest)),
            stored(&(kind, &longest))
        );
        assert_eq!(
            whole::<PortError>(&stored(&(kind, ""))),
            Ok(PortError::new(kind, ""))
        );
        let over = format!("{longest}x");
        let refused = whole::<PortError>(&stored(&(kind, &over)));
        assert_eq!(refused, Err(FormError::InvalidValue));
        // The `x` prefix puts byte `MAX_DETAIL_LEN` of the text inside a character.
        let across = format!("x{longest}");
        assert!(!across.is_char_boundary(PortError::MAX_DETAIL_LEN));
        let refused = whole::<PortError>(&stored(&(kind, &across)));
        assert_eq!(refused, Err(FormError::InvalidValue));
    }
}

#[test]
fn a_delivery_id_refuses_an_invalid_part() {
    let at_bound = "k".repeat(DeliveryKey::MAX_LEN);
    let delivery_at_bound = delivery("ci", &at_bound);
    assert_eq!(
        whole::<DeliveryId>(&stored(&("ci", &at_bound))),
        Ok(delivery_at_bound)
    );
    for (source, key) in [
        ("", "k"),
        ("ci", ""),
        ("ci", &"k".repeat(DeliveryKey::MAX_LEN + 1)),
    ] {
        let refused = whole::<DeliveryId>(&stored(&(source, key)));
        assert_eq!(refused, Err(FormError::InvalidValue), "{source:?} {key:?}");
    }
}

/// `body` with its first copy of `old` replaced by `new`; it panics where `body` holds no copy of `old`.
fn spliced(body: &[u8], old: &[u8], new: &[u8]) -> Vec<u8> {
    let at = body
        .windows(old.len())
        .position(|window| window == old)
        .expect("the body holds the bytes");
    [&body[..at], new, &body[at + old.len()..]].concat()
}

/// The golden body of `kind` with the first copy of `old` replaced by `new`.
fn edited(kind: RecordKind, make: fn(RecordKind) -> Record, old: &[u8], new: &[u8]) -> Vec<u8> {
    spliced(&encode(&make(kind)).unwrap(), old, new)
}

#[test]
fn a_body_with_a_refused_field_value_is_refused() {
    let label = edited(RecordKind::Subject, plain, b"\x07finding", b"\x07Finding");
    assert_eq!(
        decode(RecordKind::Subject, &label),
        Err(FormError::InvalidValue)
    );
    let statement = edited(RecordKind::Claim, plain, b"\x0fThe test fails.", b"\x00");
    assert_eq!(
        decode(RecordKind::Claim, &statement),
        Err(FormError::InvalidValue)
    );
    let detail = |len: usize| {
        let mut new = stored(&len);
        new.extend(std::iter::repeat_n(b'd', len));
        edited(RecordKind::SourceCursor, full, b"\x04lost", &new)
    };
    let at_bound = decode(RecordKind::SourceCursor, &detail(PortError::MAX_DETAIL_LEN));
    let Ok(Record::SourceCursor(cursor)) = at_bound else {
        panic!("a detail at its bound decodes: {at_bound:?}");
    };
    let failure = cursor
        .last_failure
        .expect("the full cursor holds a failure");
    assert_eq!(
        failure.reason().detail(),
        "d".repeat(PortError::MAX_DETAIL_LEN)
    );
    let over = decode(
        RecordKind::SourceCursor,
        &detail(PortError::MAX_DETAIL_LEN + 1),
    );
    assert_eq!(over, Err(FormError::InvalidValue));
    let unknown = edited(
        RecordKind::Wait,
        plain,
        b"00000006\x00\xf4\x03",
        b"00000006\x01\xf4\x03",
    );
    assert_eq!(
        decode(RecordKind::Wait, &unknown),
        Err(FormError::InvalidValue)
    );
}

#[test]
fn a_body_that_breaks_the_wire_format_is_malformed() {
    let option = edited(
        RecordKind::Scope,
        plain,
        b"0000001\x00\x01",
        b"0000001\x02\x01",
    );
    assert_eq!(
        decode(RecordKind::Scope, &option),
        Err(FormError::Malformed)
    );
    let flag = edited(
        RecordKind::Claim,
        plain,
        b"000000010\x00\x01\x00",
        b"000000010\x00\x02\x00",
    );
    assert_eq!(decode(RecordKind::Claim, &flag), Err(FormError::Malformed));
    let utf8 = edited(
        RecordKind::Subject,
        plain,
        b"\x07finding",
        b"\x07\xffinding",
    );
    assert_eq!(
        decode(RecordKind::Subject, &utf8),
        Err(FormError::Malformed)
    );
    let varint = edited(
        RecordKind::Task,
        plain,
        b"\xc8\x01\x01",
        &[[0xff; 10].as_slice(), &[1]].concat(),
    );
    assert_eq!(decode(RecordKind::Task, &varint), Err(FormError::Malformed));
}

#[test]
fn a_body_other_than_the_record_s_own_is_not_canonical() {
    let overlong = edited(
        RecordKind::Note,
        plain,
        b"\xc8\x01\x01",
        b"\xc8\x81\x00\x01",
    );
    assert_eq!(
        decode(RecordKind::Note, &overlong),
        Err(FormError::NotCanonical)
    );
    let (first, second) = (b"Compartment 0003", b"Compartment 0004");
    let sorted = [&first[..], second].concat();
    let unsorted = edited(
        RecordKind::Scope,
        full,
        &sorted,
        &[&second[..], first].concat(),
    );
    assert_eq!(
        decode(RecordKind::Scope, &unsorted),
        Err(FormError::NotCanonical)
    );
    let repeated = edited(
        RecordKind::Scope,
        full,
        &sorted,
        &[&first[..], first].concat(),
    );
    assert_eq!(
        decode(RecordKind::Scope, &repeated),
        Err(FormError::NotCanonical)
    );
    let publish = edited(
        RecordKind::Scope,
        full,
        b"\x04mail\x07tracker",
        b"\x07tracker\x04mail",
    );
    assert_eq!(
        decode(RecordKind::Scope, &publish),
        Err(FormError::NotCanonical)
    );
}

#[test]
fn an_unmatched_body_takes_its_own_bytes_and_no_others() {
    use super::Unmatched;
    use postcard::Error::SerializeBufferFull;
    use postcard::ser_flavors::Flavor;

    let encodings: [&[&[u8]]; 3] = [&[b"abcd"], &[b"ab", b"cd"], &[b"abcd", b""]];
    let bodies: [(&[u8], _); 6] = [
        (b"abcd", Ok(Ok(()))),
        (b"xbcd", Err(SerializeBufferFull)),
        (b"abCd", Err(SerializeBufferFull)),
        (b"abcx", Err(SerializeBufferFull)),
        (b"abcde", Ok(Err(SerializeBufferFull))),
        (b"abc", Err(SerializeBufferFull)),
    ];
    for (body, expected) in bodies {
        let mut left = Unmatched(body);
        let pushed = b"abcd".iter().try_for_each(|byte| left.try_push(*byte));
        let finalized = pushed.map(|()| left.finalize());
        assert_eq!(finalized, expected, "pushes against {body:?}");
        for parts in encodings {
            let mut left = Unmatched(body);
            let extended = parts.iter().try_for_each(|part| left.try_extend(part));
            let finalized = extended.map(|()| left.finalize());
            assert_eq!(finalized, expected, "{parts:?} against {body:?}");
        }
    }
}

#[test]
fn a_bounded_size_gives_back_the_encoded_length() {
    use super::BoundedSize;

    let size = postcard::serialize_with_flavor(&(7_u8, "abcd"), BoundedSize::default());
    assert_eq!(size.map(|size| size.0), Ok(6));
}

#[test]
fn destinations_apart_in_their_last_byte_alone_are_canonical_in_one_order() {
    let stem = "d".repeat(DestinationId::MAX_LEN - 1);
    let [first, second] = ["a", "b"].map(|end| text(DestinationId::new, &(stem.clone() + end)));
    let Record::Scope(mut scope) = plain(RecordKind::Scope) else {
        unreachable!("plain(Scope) is a scope");
    };
    scope.authority = Authority::empty()
        .with_publish(first.clone())
        .with_publish(second.clone());
    let scope = Record::Scope(scope);
    let body = encode(&scope).expect("a scope at the level encodes");
    let in_order = stored(&[&first, &second]);
    let swapped = spliced(&body, &in_order, &stored(&[&second, &first]));
    assert_eq!(
        decode(RecordKind::Scope, &swapped),
        Err(FormError::NotCanonical)
    );
    assert_eq!(decode(RecordKind::Scope, &body), Ok(scope));
}

/// The plain scope's body with its empty alias set and its absent purpose, each one byte 0 behind the default
/// name, replaced by `aliases` and `purpose`.
fn plain_scope_with(aliases: &[u8], purpose: &[u8]) -> Vec<u8> {
    let name = ScopeName::of(scope_id());
    let name = [&[32][..], name.as_str().as_bytes()].concat();
    let old = [&name[..], &[0, 0]].concat();
    edited(
        RecordKind::Scope,
        plain,
        &old,
        &[&name[..], aliases, purpose].concat(),
    )
}

#[test]
fn a_stored_alias_set_is_bounded_sorted_and_free_of_repeats() {
    let alias = |name: &str| text(Alias::new, name);
    let one = AliasSet::new([alias("nightly"), alias("CI"), alias("nightly")]).unwrap();
    let other = AliasSet::new([alias("CI"), alias("nightly")]).unwrap();
    let expected: &[u8] = &[&[2, 2][..], b"CI", &[7], b"nightly"].concat();
    assert_eq!(stored(&one), expected);
    assert_eq!(stored(&other), expected);
    // `aa` stands before `b` by text and behind it by its length-prefixed bytes.
    let by_text: &[u8] = &[2, 2, b'a', b'a', 1, b'b'];
    let pair = AliasSet::new([alias("b"), alias("aa"), alias("b")]).unwrap();
    assert_eq!(stored(&pair), by_text);
    let Record::Scope(mut paired) = plain(RecordKind::Scope) else {
        unreachable!("plain(Scope) is a scope");
    };
    paired.aliases = pair;
    assert_eq!(
        decode(RecordKind::Scope, &plain_scope_with(by_text, &[0])),
        Ok(Record::Scope(paired))
    );
    let by_length = plain_scope_with(&[2, 1, b'b', 2, b'a', b'a'], &[0]);
    assert_eq!(
        decode(RecordKind::Scope, &by_length),
        Err(FormError::NotCanonical)
    );
    // `alias 00` to `alias 16` stand in ascending byte order.
    let names: Vec<String> = (0..17).map(|i| format!("alias {i:02}")).collect();
    let Record::Scope(mut sixteen) = plain(RecordKind::Scope) else {
        unreachable!("plain(Scope) is a scope");
    };
    sixteen.aliases = AliasSet::new(names[..16].iter().map(|name| alias(name))).unwrap();
    assert_eq!(
        decode(
            RecordKind::Scope,
            &plain_scope_with(&stored(&names[..16]), &[0])
        ),
        Ok(Record::Scope(sixteen))
    );
    // Stored aliases that differ in ASCII case or in an outer space read back as four members.
    let near = [" CI", "CI", "CI ", "ci"];
    let Record::Scope(mut distinct) = plain(RecordKind::Scope) else {
        unreachable!("plain(Scope) is a scope");
    };
    distinct.aliases = AliasSet::new(near.map(alias)).unwrap();
    assert_eq!(
        decode(
            RecordKind::Scope,
            &plain_scope_with(&stored(&near[..]), &[0])
        ),
        Ok(Record::Scope(distinct))
    );
    let mut repeated_at_its_place = names[..16].to_vec();
    repeated_at_its_place.insert(1, names[0].clone());
    let out_of_order = [names[1].clone(), names[0].clone()];
    let repeated = [names[0].clone(), names[0].clone()];
    for (case, list, refusal) in [
        ("17 distinct", &names[..], FormError::InvalidValue),
        (
            "16 distinct and a repeat",
            &repeated_at_its_place,
            FormError::NotCanonical,
        ),
        ("out of order", &out_of_order, FormError::NotCanonical),
        ("a repeat", &repeated, FormError::NotCanonical),
    ] {
        let body = plain_scope_with(&stored(list), &[0]);
        assert_eq!(decode(RecordKind::Scope, &body), Err(refusal), "{case}");
    }
}

#[test]
fn a_stored_purpose_reads_as_its_type_judges_it() {
    let with = |purpose: &[u8]| plain_scope_with(&[0], purpose);
    let empty = with(&[1, 0]);
    assert_eq!(
        decode(RecordKind::Scope, &empty),
        Err(FormError::InvalidValue)
    );
    let two_lines = with(&[&[1][..], &stored("two\nlines")].concat());
    assert_eq!(
        decode(RecordKind::Scope, &two_lines),
        Err(FormError::InvalidValue)
    );
    let tagged = with(&[&[1][..], &stored("a\u{e0001}b")].concat());
    assert_eq!(
        decode(RecordKind::Scope, &tagged),
        Err(FormError::InvalidValue)
    );
    let kept = " \u{5d0}e\u{301} ";
    let one_line = with(&[&[1][..], &stored(kept)].concat());
    let Record::Scope(mut expected) = plain(RecordKind::Scope) else {
        unreachable!("plain(Scope) is a scope");
    };
    expected.purpose = Some(text(Purpose::new, kept));
    assert_eq!(
        decode(RecordKind::Scope, &one_line),
        Ok(Record::Scope(expected))
    );
}

#[test]
fn a_stored_purpose_refuses_each_bound_of_the_hidden_ranges() {
    let Record::Scope(plain_scope) = plain(RecordKind::Scope) else {
        unreachable!("plain(Scope) is a scope");
    };
    let listed = |code: u32| {
        HIDDEN
            .iter()
            .any(|&(low, high)| (low..=high).contains(&code))
    };
    let mut judged = 0;
    for &(low, high) in &HIDDEN {
        let sides = [
            low.checked_sub(1),
            Some(low),
            Some(high),
            high.checked_add(1),
        ];
        for code in sides.into_iter().flatten() {
            let c = char::from_u32(code).expect("each bound and neighbour is a scalar value");
            let written = format!("a{c}b");
            let purpose = [&[1][..], &stored(written.as_str())].concat();
            let body = plain_scope_with(&[0], &purpose);
            let want = if listed(code) {
                Err(FormError::InvalidValue)
            } else {
                let mut kept = plain_scope.clone();
                kept.purpose = Some(text(Purpose::new, &written));
                Ok(Record::Scope(kept))
            };
            let read = decode(RecordKind::Scope, &body);
            assert_eq!(read, want, "a stored purpose with U+{code:04X}");
            judged += 1;
        }
    }
    assert_eq!(
        judged,
        HIDDEN.len() * 4 - 1,
        "U+0000 alone has no scalar below it"
    );
}

/// For a root scope and a delegated one, each of the 16 combinations of `name`, `aliases`, `purpose` and
/// `state` decodes as stored, including combinations where an alias equals `name`.
#[test]
fn a_scope_with_any_setting_of_its_four_fields_decodes_as_stored() {
    let Record::Scope(base) = plain(RecordKind::Scope) else {
        unreachable!("plain(Scope) is a scope");
    };
    let named_twice = ["builds", base.name.as_str()].map(|name| text(Alias::new, name));
    for setting in 0..16u8 {
        for parent in [None, Some(parent_scope())] {
            let mut scope = Scope {
                parent,
                ..base.clone()
            };
            if setting & 1 != 0 {
                scope.name = text(ScopeName::new, "builds");
            }
            if setting & 2 != 0 {
                scope.aliases = AliasSet::new(named_twice.clone()).unwrap();
            }
            if setting & 4 != 0 {
                scope.purpose = Some(text(Purpose::new, "Keep the build green."));
            }
            if setting & 8 != 0 {
                scope.state = ScopeState::Archived;
            }
            let record = Record::Scope(scope);
            let bytes = encode(&record).expect("a scope at the level encodes");
            assert_eq!(
                decode(RecordKind::Scope, &bytes),
                Ok(record),
                "setting {setting:#06b} under {parent:?}"
            );
        }
    }
}

/// `run()`, which names `case` on standard error before a panic inside it, an assertion's among them, goes on.
fn naming<T>(case: &str, run: impl FnOnce() -> T) -> T {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(run)).unwrap_or_else(|panic| {
        eprintln!("failed on {case}");
        std::panic::resume_unwind(panic)
    })
}

/// Decodes `bytes` as `kind`, naming `case`, `kind` and the bytes before a panic goes on, and checks that a
/// record it returns is of `kind` and encodes to `raised(kind, bytes)` where the first byte of `bytes` is below
/// `kind.level()`, and to `bytes` otherwise.
fn decodes_to_its_own_body(case: &str, kind: RecordKind, bytes: &[u8]) {
    let decoded = naming(&format!("{case}, read as {kind:?}: {bytes:02x?}"), || {
        decode(kind, bytes)
    });
    if let Ok(record) = decoded {
        assert_eq!(record.kind(), kind, "{case} as {kind:?}");
        let own = if u64::from(bytes[0]) < kind.level().get() {
            let own = raised(kind, bytes);
            assert_eq!(lowered(kind, &own), bytes, "{case} as {kind:?}");
            own
        } else {
            bytes.to_vec()
        };
        assert_eq!(encode(&record), Ok(own), "{case} as {kind:?}");
    }
}

#[test]
fn a_body_under_another_kind_or_random_bytes_never_panics() {
    for (golden_kind, body) in every_body() {
        for kind in RecordKind::ALL
            .into_iter()
            .filter(|kind| *kind != golden_kind)
        {
            decodes_to_its_own_body(&format!("the {golden_kind:?} golden"), kind, &body);
        }
    }
    let bodies: Vec<(RecordKind, Vec<u8>)> = every_body().collect();
    for seed in SEEDS {
        let mut d = Draws(seed);
        for kind in RecordKind::ALL {
            let len = d.below(300) as usize;
            let random: Vec<u8> = (0..len).map(|_| d.next() as u8).collect();
            let tagged = [&[1][..], &random].concat();
            let level = u8::try_from(kind.level().get()).expect("a one-byte level");
            let (kind_of, golden) = &bodies[d.below(bodies.len() as u64) as usize];
            let mut body = golden.clone();
            let at = d.below(body.len() as u64) as usize;
            body[at] ^= 1 << d.below(8);
            let mut cases = vec![
                ("random", random.clone()),
                ("tagged", tagged),
                ("flipped", body),
            ];
            if level != 1 {
                cases.push((
                    "tagged at the kind's level",
                    [&[level][..], &random].concat(),
                ));
            }
            for (name, bytes) in cases {
                let case = format!("seed {seed}, {name} bytes, golden {kind_of:?}");
                decodes_to_its_own_body(&case, kind, &bytes);
            }
        }
    }
}

#[test]
fn every_bit_flip_of_a_golden_is_refused_or_its_own_body() {
    for (kind, body) in every_body() {
        for at in 0..body.len() {
            for bit in 0..8 {
                let mut flipped = body.clone();
                flipped[at] ^= 1 << bit;
                let case = format!("the {kind:?} golden, byte {at} bit {bit}");
                decodes_to_its_own_body(&case, kind, &flipped);
            }
        }
    }
}

/// The key of `kind` whose minted id has the 16 bytes `bytes`, built through `mint`.
fn minted_key(kind: RecordKind, bytes: [u8; 16]) -> Key {
    match kind {
        RecordKind::Scope => Key::Scope(minted(bytes)),
        RecordKind::Event => Key::Event(minted(bytes)),
        RecordKind::Task => Key::Task(minted(bytes)),
        RecordKind::Wait => Key::Wait(minted(bytes)),
        RecordKind::TraceEntry => Key::TraceEntry(minted(bytes)),
        RecordKind::Subject => Key::Subject(minted(bytes)),
        RecordKind::Link => Key::Link(minted(bytes)),
        RecordKind::Claim => Key::Claim(minted(bytes)),
        RecordKind::Note => Key::Note(minted(bytes)),
        RecordKind::Spend => Key::Spend(minted(bytes)),
        RecordKind::Operation | RecordKind::SourceCursor | RecordKind::Connection => {
            unreachable!("{kind:?} has no minted id")
        }
    }
}

/// A pair of keys of `kind` drawn from `d`, each with the raw key bytes it was built from. The second key keeps
/// a drawn prefix of the first key's id, so pairs that differ only in a low byte occur. A source's length is
/// drawn apart from its characters and the pair shares a prefix of characters, so sources of different lengths,
/// one a prefix of the other, also occur.
fn key_pair(kind: RecordKind, d: &mut Draws) -> [(Key, Vec<u8>); 2] {
    let first: [u8; 32] = d.bytes();
    let mut second: [u8; 32] = d.bytes();
    let (from, len) = match kind {
        RecordKind::Operation => (0, 32),
        RecordKind::SourceCursor | RecordKind::Connection => (1, 5),
        _ => (0, 16),
    };
    let shared = d.below(len) as usize;
    second[from..from + shared].copy_from_slice(&first[from..from + shared]);
    let make = |bytes: &[u8; 32]| match kind {
        RecordKind::Operation => (
            Key::Operation(OperationId::from_bytes(*bytes)),
            bytes.to_vec(),
        ),
        RecordKind::SourceCursor => {
            let len = 1 + bytes[0] as usize % 4;
            let source: String = bytes[1..=len]
                .iter()
                .map(|b| ['a', 'b', '\u{e9}'][*b as usize % 3])
                .collect();
            let raw = source.as_bytes().to_vec();
            (Key::SourceCursor(text(SourceId::new, &source)), raw)
        }
        RecordKind::Connection => {
            let len = 1 + bytes[0] as usize % 4;
            let id: String = bytes[1..=len]
                .iter()
                .map(|b| ['a', 'b', '-'][*b as usize % 3])
                .collect();
            let raw = id.as_bytes().to_vec();
            (Key::Connection(text(ConnectionId::new, &id)), raw)
        }
        _ => {
            let id: [u8; 16] = bytes[..16].try_into().expect("16 of 32 bytes");
            (minted_key(kind, id), id.to_vec())
        }
    };
    [make(&first), make(&second)]
}

#[test]
fn key_bytes_sort_as_keys_sort() {
    let sources = ["a", "aa", "b"].map(|source| Key::SourceCursor(text(SourceId::new, source)));
    for left in &sources {
        for right in &sources {
            assert_eq!(
                left.to_bytes().cmp(&right.to_bytes()),
                left.cmp(right),
                "{left:?} {right:?}"
            );
        }
    }
    let mut pairs = [RecordKind::SourceCursor, RecordKind::Connection].map(|kind| (kind, 0, 0));
    for seed in SEEDS {
        let mut d = Draws(seed);
        for kind in RecordKind::ALL {
            let [(left, left_raw), (right, right_raw)] = key_pair(kind, &mut d);
            for (key, raw) in [(&left, &left_raw), (&right, &right_raw)] {
                assert_eq!(key.to_bytes(), *raw, "{kind:?} seed {seed}");
                assert_eq!(
                    Key::from_bytes(kind, raw).as_ref(),
                    Ok(key),
                    "{kind:?} seed {seed}"
                );
            }
            for (a, b) in [(&left, &right), (&right, &left), (&left, &left)] {
                assert_eq!(
                    a.to_bytes().cmp(&b.to_bytes()),
                    a.cmp(b),
                    "{a:?} {b:?} seed {seed}"
                );
            }
            for (text_kind, prefix_pairs, apart_pairs) in &mut pairs {
                if kind == *text_kind && left_raw != right_raw {
                    if left_raw.starts_with(&right_raw) || right_raw.starts_with(&left_raw) {
                        *prefix_pairs += 1;
                    } else {
                        *apart_pairs += 1;
                    }
                }
            }
        }
    }
    for (kind, prefix_pairs, apart_pairs) in pairs {
        assert!(
            prefix_pairs > 0,
            "a {kind:?} key a proper prefix of the other"
        );
        assert!(
            apart_pairs > 0,
            "two {kind:?} keys, neither a prefix of the other"
        );
    }
}

/// A source, the same source followed by a NUL and the same source followed by a space are three keys, in that
/// order, each with its own literal bytes.
#[test]
fn source_keys_keep_a_trailing_nul_and_space() {
    let cases: [(&str, &[u8]); 3] = [("a", b"a"), ("a\0", b"a\x00"), ("a ", b"a\x20")];
    let keys = cases.map(|(source, raw)| {
        let key = Key::SourceCursor(text(SourceId::new, source));
        assert_eq!(key.to_bytes(), raw, "{source:?}");
        assert_eq!(
            Key::from_bytes(RecordKind::SourceCursor, raw).as_ref(),
            Ok(&key)
        );
        key
    });
    assert!(keys[0] < keys[1] && keys[1] < keys[2]);
    assert!(keys[0].to_bytes() < keys[1].to_bytes() && keys[1].to_bytes() < keys[2].to_bytes());
}

#[test]
fn source_keys_keep_their_case_and_a_leading_space() {
    let cases: [(&str, &[u8]); 6] = [
        (" a", b"\x20a"),
        ("A", b"A"),
        ("a", b"a"),
        ("aB", b"aB"),
        ("ab", b"ab"),
        ("\u{c9}", b"\xc3\x89"),
    ];
    let keys = cases.map(|(source, raw)| {
        let key = Key::SourceCursor(text(SourceId::new, source));
        assert_eq!(key.to_bytes(), raw, "{source:?}");
        assert_eq!(
            Key::from_bytes(RecordKind::SourceCursor, raw).as_ref(),
            Ok(&key),
            "{source:?}"
        );
        key
    });
    for pair in keys.windows(2) {
        assert!(pair[0] < pair[1], "{pair:?}");
        assert!(pair[0].to_bytes() < pair[1].to_bytes(), "{pair:?}");
    }
}

#[test]
fn key_bytes_of_a_minted_id_hold_its_time_first() {
    let at_millis = 0x0102_0304_0506;
    let task = TaskId::mint(at(at_millis), 0x0708_090a_0b0c_0d0e_0f10)
        .expect("a time inside the id range");
    let bytes = Key::Task(task).to_bytes();
    assert_eq!(
        bytes,
        [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16]
    );
    let later = TaskId::mint(at(at_millis + 1), 0).expect("a time inside the id range");
    assert!(bytes < Key::Task(later).to_bytes());
}

#[test]
fn bytes_of_another_shape_are_no_key() {
    for kind in RecordKind::ALL {
        let len = match kind {
            RecordKind::Operation => 32,
            RecordKind::SourceCursor => continue,
            _ => 16,
        };
        for wrong in [0, 1, len - 1, len + 1, 2 * len] {
            assert_eq!(
                Key::from_bytes(kind, &vec![7; wrong]),
                Err(FormError::NotAKey(kind))
            );
        }
    }
    let source = RecordKind::SourceCursor;
    let longest = "s".repeat(SourceId::MAX_LEN);
    assert_eq!(
        Key::from_bytes(source, longest.as_bytes()),
        Ok(Key::SourceCursor(text(SourceId::new, &longest)))
    );
    let over = "s".repeat(SourceId::MAX_LEN + 1);
    for refused in [&b""[..], over.as_bytes(), b"\xff", b"a\xc3"] {
        assert_eq!(
            Key::from_bytes(source, refused),
            Err(FormError::NotAKey(source))
        );
    }
}

#[test]
fn seeded_delivery_bytes_are_the_stored_form() {
    for seed in SEEDS {
        naming(&format!("DeliveryId seed {seed}"), || {
            let id = Draws(seed).delivery();
            assert_eq!(id.to_bytes(), stored(&id));
            assert_eq!(whole::<DeliveryId>(&id.to_bytes()), Ok(id));
        });
    }
}

/// The cases cover whitespace, controls, uppercase and lowercase letters, a combining mark, a byte order mark,
/// and all four UTF-8 widths.
fn texts_of_every_character() -> Vec<String> {
    let characters = [
        ' ',
        '\t',
        '\n',
        '\r',
        '\0',
        '\u{7f}',
        'a',
        'A',
        'z',
        'Z',
        '0',
        '/',
        '\\',
        '.',
        '%',
        '\u{e9}',
        '\u{c9}',
        '\u{df}',
        '\u{130}',
        '\u{301}',
        '\u{feff}',
        '\u{20ac}',
        '\u{1f600}',
        '\u{10ffff}',
    ];
    let pairs = [
        "\r\n",
        "x\r\nx",
        "x  x",
        "\n\n",
        "e\u{301}",
        "\u{feff}\u{feff}",
    ]
    .map(String::from);
    characters
        .iter()
        .flat_map(|c| {
            [
                format!("{c}x"),
                format!("x{c}x"),
                format!("x{c}"),
                format!("{c}"),
            ]
        })
        .chain(pairs)
        .collect()
}

#[test]
fn every_text_type_and_a_detail_keep_every_character() {
    macro_rules! opaque {
        ($($name:ident),+) => {$(
            for text_of in texts_of_every_character() {
                let value = text($name::new, &text_of);
                let bytes = stored(text_of.as_str());
                assert_eq!(stored(&value), bytes, "{} {text_of:?}", stringify!($name));
                assert_eq!(whole::<$name>(&bytes), Ok(value), "{} {text_of:?}", stringify!($name));
            }
        )+};
    }
    opaque!(
        SourceId,
        DeliveryKey,
        DestinationId,
        ModelVersion,
        InstructionVersion
    );
    opaque!(CommitId, Alias, Receipt, Locator, Statement);
    for text_of in texts_of_every_character() {
        let kind = PortErrorKind::Refused;
        let error = PortError::new(kind, &text_of);
        let bytes = stored(&(kind, &text_of));
        assert_eq!(stored(&error), bytes, "{text_of:?}");
        assert_eq!(whole::<PortError>(&bytes), Ok(error), "{text_of:?}");
    }
}

#[test]
fn source_keys_and_delivery_bytes_keep_every_character() {
    for text_of in texts_of_every_character() {
        let raw = text_of.as_bytes();
        let source = text(SourceId::new, &text_of);
        let key = Key::SourceCursor(source);
        assert_eq!(key.to_bytes(), raw, "{text_of:?}");
        assert_eq!(
            Key::from_bytes(RecordKind::SourceCursor, raw).as_ref(),
            Ok(&key),
            "{text_of:?}"
        );
        let len = u8::try_from(raw.len()).expect("a text of at most six bytes");
        let as_source = [&[len][..], raw, &[1, b'k']].concat();
        assert_eq!(delivery(&text_of, "k").to_bytes(), as_source, "{text_of:?}");
        let as_key = [&[1, b's', len][..], raw].concat();
        assert_eq!(delivery("s", &text_of).to_bytes(), as_key, "{text_of:?}");
    }
    let longest = "s".repeat(SourceId::MAX_LEN);
    let key = Key::SourceCursor(text(SourceId::new, &longest));
    assert_eq!(key.to_bytes(), longest.as_bytes());
}

/// The 10-byte varint of `u64::MAX`.
const LARGEST: [u8; 10] = [0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x01];

#[test]
fn records_keep_the_largest_numbers() {
    let largest = at(u64::MAX);
    let mut records = vec![];
    for kind in RecordKind::ALL {
        let mut record = if kind == RecordKind::Wait {
            plain(kind)
        } else {
            full(kind)
        };
        // Each arm returns its count of fields set to `u64::MAX`.
        let fields = match &mut record {
            Record::Scope(scope) => {
                scope.goal_version = GoalVersion::new(u64::MAX).expect("above the start");
                scope.budget = Budget::capped_at(Cost::from_billionths(u64::MAX));
                scope.paused_at = Some(largest);
                scope.created_at = largest;
                4
            }
            Record::Task(task) => {
                task.fencing_token = FencingToken::new(u64::MAX).expect("any number");
                task.lease_expires_at = Some(largest);
                task.created_at = largest;
                3
            }
            Record::Wait(wait) => {
                wait.deadline = largest;
                wait.created_at = largest;
                2
            }
            Record::TraceEntry(entry) => {
                entry.cost = Cost::from_billionths(u64::MAX);
                entry.created_at = largest;
                entry.started_at = Some(largest);
                entry.ended_at = Some(largest);
                4
            }
            Record::SourceCursor(cursor) => {
                cursor.position = Position::new(u64::MAX).expect("above the start");
                cursor.checked_at = Some(largest);
                let failure = PortError::new(PortErrorKind::Refused, "no");
                cursor.last_failure = Some(IntakeFailure::new(largest, failure));
                cursor.stale_after_ms = u64::MAX;
                cursor.pending_after_ms = u64::MAX;
                cursor.pending_alert_at = Some(largest);
                cursor.created_at = largest;
                7
            }
            Record::Event(Event { created_at, .. })
            | Record::Operation(Operation { created_at, .. })
            | Record::Subject(Subject { created_at, .. })
            | Record::Link(Link { created_at, .. })
            | Record::Claim(Claim { created_at, .. })
            | Record::Note(Note { created_at, .. })
            | Record::Connection(Connection { created_at, .. }) => {
                *created_at = largest;
                1
            }
            Record::Spend(spend) => {
                spend.settled = Cost::from_billionths(u64::MAX);
                for hold in &mut spend.holds {
                    hold.amount = Cost::from_billionths(u64::MAX);
                    hold.reserved_at = largest;
                    hold.call = hold.call.map(|(run, _)| (run, u64::MAX));
                }
                spend.created_at = largest;
                7
            }
        };
        records.push((kind, record, fields));
    }
    let total: usize = records.iter().map(|(_, _, fields)| fields).sum();
    assert_eq!(
        total,
        32 + 1 + 1,
        "the base's 32 largest numbers, a connection's created_at and the position of a hold's call"
    );
    for (kind, record, fields) in records {
        let body = encode(&record).expect("a record at the level encodes");
        let written = body
            .windows(LARGEST.len())
            .filter(|window| *window == LARGEST)
            .count();
        assert_eq!(written, fields, "{kind:?}");
        assert_eq!(decode(kind, &body), Ok(record), "{kind:?}");
    }
}

/// The 5-byte varint of `u32::MAX`.
const LARGEST_U32: [u8; 5] = [0xff, 0xff, 0xff, 0xff, 0x0f];

#[test]
fn a_task_keeps_the_largest_count_of_grants() {
    let Record::Task(mut task) = full(RecordKind::Task) else {
        unreachable!("the full task")
    };
    task.grants_since_step = u32::MAX;
    let record = Record::Task(task);
    let body = encode(&record).expect("a task at the level encodes");
    let found: Vec<usize> = body
        .windows(LARGEST_U32.len())
        .enumerate()
        .filter(|(_, window)| *window == LARGEST_U32)
        .map(|(at, _)| at)
        .collect();
    let [count] = found[..] else {
        panic!("one count of five bytes: {found:?}")
    };
    assert_eq!(
        decode(RecordKind::Task, &body),
        Ok(record),
        "the count reads back"
    );
    let mut wider = body;
    wider[count + LARGEST_U32.len() - 1] = 0x1f;
    let past = decode(RecordKind::Task, &wider);
    assert_eq!(past, Err(FormError::Malformed), "a count past 32 bits");
}

#[test]
fn form_errors_read_as_text() {
    let kind = RecordKind::Event;
    let texts = [
        (FormError::Truncated, "the bytes end inside the body"),
        (FormError::ZeroTag, "the body's tag is 0"),
        (
            FormError::NewerThanReader {
                kind,
                stored: 2,
                reader: 1,
            },
            "the Event body is at version 2, above the reader's 1",
        ),
        (
            FormError::TagMismatch {
                kind,
                tag: 1,
                body: 2,
            },
            "the Event body's tag 1 differs from its schema version 2",
        ),
        (FormError::TrailingBytes, "bytes follow the body"),
        (FormError::Malformed, "the bytes break the wire format"),
        (
            FormError::InvalidValue,
            "a field holds a value its type refuses",
        ),
        (
            FormError::NotCanonical,
            "the body differs from the record's own body",
        ),
        (
            FormError::NotCurrent { kind, version: 1 },
            "the Event record is at schema version 1, off its kind's level",
        ),
        (FormError::NotAKey(kind), "the bytes are no Event key"),
        (FormError::TooLarge, "the body is longer than 1048576 bytes"),
    ];
    for (error, text) in texts {
        assert_eq!(error.to_string(), text);
    }
}

/// The decoder rejects a padded encoding of the body's level tag. A tag cut inside its varint is truncated, and
/// a tag varint longer than a `u64` is malformed.
#[test]
fn a_padded_cut_or_overflowing_tag_is_refused() {
    for (kind, tag, at, body) in tagged_bodies() {
        let tag_byte = u8::try_from(tag).expect("a one-byte tag");
        let padded = replaced(&body, 0, &[0x80 | tag_byte, 0x00]);
        assert_eq!(
            decode(kind, &padded),
            Err(FormError::NotCanonical),
            "{kind:?} at tag {tag}"
        );
        assert_eq!(decode(kind, &[0x81]), Err(FormError::Truncated), "{kind:?}");
        let overflowing = replaced(&body, 0, &[0xff; 10]);
        assert_eq!(
            decode(kind, &overflowing),
            Err(FormError::Malformed),
            "{kind:?}"
        );
        let terminated: &[u8] = &[0x82, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x02];
        let past_u64 = replaced(&body, 0, terminated);
        assert_eq!(
            decode(kind, &past_u64),
            Err(FormError::Malformed),
            "{kind:?}"
        );
        let field_past_u64 = replaced(&body, at, terminated);
        assert_eq!(
            decode(kind, &field_past_u64),
            Err(FormError::Malformed),
            "{kind:?}"
        );
        let reader = kind.level().get();
        let above = u8::try_from(reader + 1).expect("a one-byte tag");
        let newer = FormError::NewerThanReader {
            kind,
            stored: reader + 1,
            reader,
        };
        assert_eq!(
            decode(kind, &replaced(&body, 0, &[above])),
            Err(newer),
            "{kind:?}"
        );
        let padded_newer = replaced(&body, 0, &[0x80 | above, 0x00]);
        assert_eq!(
            decode(kind, &padded_newer),
            Err(FormError::NotCanonical),
            "{kind:?}"
        );
        let padded_zero = replaced(&body, 0, &[0x80, 0x00]);
        assert_eq!(
            decode(kind, &padded_zero),
            Err(FormError::ZeroTag),
            "{kind:?}"
        );
    }
    for (kind, body) in level_1_bodies() {
        let refused = if kind == RecordKind::Spend {
            FormError::Malformed
        } else {
            FormError::Truncated
        };
        assert_eq!(
            decode(kind, &replaced(&body, 0, &[0x82, 0x00])),
            Err(refused),
            "a padded tag 2 over a level 1 {kind:?} body"
        );
    }
}

/// The two cross-field rules stay with the kernel: a scope whose `scope` differs from its `id`, and a task with
/// a lease holder and no expiry, each decode as stored.
#[test]
fn a_record_that_breaks_a_cross_field_rule_decodes_as_stored() {
    let Record::Scope(mut scope) = full(RecordKind::Scope) else {
        unreachable!("full(Scope) is a scope");
    };
    scope.scope = parent_scope();
    assert!(!scope.is_well_formed());
    let scope = Record::Scope(scope);
    let bytes = encode(&scope).expect("a scope at the level encodes");
    // The id follows the tag; the scope field stands before the compartment, `created_at` and
    // `schema_version`, which take the last 16, 2 and 1 bytes.
    assert_eq!(bytes[1..17], *b"Scope id 0000001");
    let scope_at = bytes.len() - 35;
    assert_eq!(bytes[scope_at..scope_at + 16], *b"Scope id 0000002");
    assert_eq!(decode(RecordKind::Scope, &bytes), Ok(scope));
    let Record::Task(mut task) = plain(RecordKind::Task) else {
        unreachable!("plain(Task) is a task");
    };
    task.lease_holder = Some(worker_id());
    assert!(!task.is_well_formed());
    let task = Record::Task(task);
    let bytes = encode(&task).expect("a task at the level encodes");
    assert_eq!(decode(RecordKind::Task, &bytes), Ok(task));
}

#[test]
fn a_record_whose_fields_hold_one_value_decodes_as_stored() {
    let mut records = vec![];
    for kind in RecordKind::ALL {
        let mut record = plain(kind);
        match &mut record {
            Record::Scope(scope) => {
                scope.parent = Some(scope.id);
                scope.compartment = CompartmentId::of(scope.id);
                scope.authority = Authority::empty().with_read(scope.compartment);
                scope.paused_at = Some(scope.created_at);
            }
            Record::Task(task) => {
                task.parent_task = Some(task.id);
                task.lease_holder = Some(WorkerId::from_bytes(task.id.to_bytes()));
                task.lease_expires_at = Some(task.created_at);
            }
            Record::Wait(wait) => {
                wait.task = TaskId::from_bytes(wait.correlation_id.to_bytes());
                wait.deadline = wait.created_at;
            }
            Record::Link(link) => {
                link.to = link.from;
                link.evidence = vec![EvidenceRef::Event(event_id()); 2];
            }
            Record::SourceCursor(cursor) => {
                cursor.checked_at = Some(cursor.created_at);
                let failure = PortError::new(PortErrorKind::Refused, "ci");
                cursor.last_failure = Some(IntakeFailure::new(cursor.created_at, failure));
                cursor.pending_alert_at = Some(cursor.created_at);
            }
            Record::Note(note) => {
                note.subjects = vec![SubjectId::from_bytes(note.id.to_bytes()); 2];
                note.sources = vec![Key::Note(note.id), Key::Note(note.id)];
            }
            Record::Event(event) => {
                event.task = Some(TaskId::from_bytes(event.id.to_bytes()));
                event.correlation_id = Some(CorrelationId::from_bytes(event.id.to_bytes()));
                event.subjects = vec![SubjectId::from_bytes(event.id.to_bytes())];
            }
            Record::Claim(claim) => {
                claim.evidence =
                    vec![EvidenceRef::Trace(TraceId::from_bytes(claim.id.to_bytes())); 2];
                claim.origin_run = RunId::from_bytes(claim.subject.to_bytes());
            }
            Record::Operation(operation) => {
                operation.payload_hash = hash_of_bytes(*operation.id.as_bytes());
            }
            Record::TraceEntry(entry) => {
                entry.task = TaskId::from_bytes(entry.id.to_bytes());
                entry.run = RunId::from_bytes(entry.id.to_bytes());
            }
            Record::Subject(subject) => {
                subject.aliases = vec![text(Alias::new, subject.kind.as_str()); 2];
            }
            Record::Spend(spend) => {
                let correlation = CorrelationId::from_bytes(spend.scope.to_bytes());
                let amount = Cost::from_billionths(spend.created_at.as_millis());
                spend.settled = amount;
                let hold = Hold {
                    call: Some((RunId::from_bytes(spend.scope.to_bytes()), 200)),
                    ..Hold::new(correlation, amount, spend.created_at)
                };
                spend.holds = vec![hold; 2];
            }
            Record::Connection(connection) => {
                connection.connector = text(ConnectorName::new, connection.id.as_str());
                connection.connector_version = text(ConnectorVersion::new, connection.id.as_str());
                connection.definition = Some(connection.manifest);
                connection.credentials = vec![text(CredentialRef::new, connection.id.as_str()); 2];
            }
        }
        records.push((kind, record));
    }
    let connection = records
        .iter()
        .find_map(|(_, record)| match record {
            Record::Connection(connection) => Some(connection),
            _ => None,
        })
        .expect("the fixtures hold a connection");
    let id = connection.id.as_str();
    assert_eq!(
        connection.connector.as_str(),
        id,
        "the connector holds the id's text"
    );
    assert_eq!(
        connection.connector_version.as_str(),
        id,
        "the version holds the id's text"
    );
    assert_eq!(
        connection.definition,
        Some(connection.manifest),
        "the definition is the manifest"
    );
    let credentials: Vec<&str> = connection
        .credentials
        .iter()
        .map(CredentialRef::as_str)
        .collect();
    assert_eq!(credentials, [id, id], "two credentials of the id's text");
    for (kind, record) in records {
        let body = encode(&record).expect("a record at the level encodes");
        assert_eq!(decode(kind, &body), Ok(record), "{kind:?}");
    }
}

/// A publish set sorts by the text of its members: `aa` before `b`, the opposite of the order of their
/// length-prefixed bytes.
#[test]
fn a_publish_set_sorts_by_text_not_by_its_bytes() {
    let (aa, b) = (
        text(DestinationId::new, "aa"),
        text(DestinationId::new, "b"),
    );
    let one = Authority::empty()
        .with_publish(aa.clone())
        .with_publish(b.clone());
    let other = Authority::empty().with_publish(b).with_publish(aa);
    let expected: &[u8] = &[0, 2, 2, b'a', b'a', 1, b'b'];
    assert_eq!(stored(&one), expected);
    assert_eq!(stored(&other), expected);
    let Record::Scope(mut scope) = plain(RecordKind::Scope) else {
        unreachable!("plain(Scope) is a scope");
    };
    scope.authority = one;
    let scope = Record::Scope(scope);
    let body = encode(&scope).expect("a scope at the level encodes");
    assert_eq!(decode(RecordKind::Scope, &body), Ok(scope));
    let reversed: &[u8] = &[0, 2, 1, b'b', 2, b'a', b'a'];
    let swapped = spliced(&body, expected, reversed);
    assert_eq!(
        decode(RecordKind::Scope, &swapped),
        Err(FormError::NotCanonical)
    );
}

/// A list of 128 members takes a two-byte count, and its members keep their order and their repeats.
#[test]
fn a_list_of_128_members_keeps_its_order_and_repeats() {
    let Record::Note(mut note) = plain(RecordKind::Note) else {
        unreachable!("plain(Note) is a note");
    };
    note.subjects = (0..128u8)
        .map(|i| {
            let n = if i == 100 { 7 } else { 127 - i };
            SubjectId::from_bytes([n; 16])
        })
        .collect();
    let note = Record::Note(note);
    let body = encode(&note).expect("a note at the level encodes");
    assert_eq!(
        body[17..19],
        [0x80, 0x01],
        "128 as a two-byte count after the tag and the id"
    );
    assert_eq!(decode(RecordKind::Note, &body), Ok(note));
}

/// `make` receives 7 at adjacent indices 100 and 101 and again at index 120.
fn members_128<T>(make: impl Fn(u8) -> T) -> Vec<T> {
    (0..128u8)
        .map(|i| make(if i == 100 || i == 101 { 7 } else { 127 - i }))
        .collect()
}

#[test]
fn every_list_of_128_members_keeps_its_order_and_repeats() {
    let subjects = members_128(|n| SubjectId::from_bytes([n; 16]));
    let aliases = members_128(|n| text(Alias::new, &format!("alias {n}")));
    let evidence = members_128(|n| match n % 3 {
        0 => EvidenceRef::Event(EventId::from_bytes([n; 16])),
        1 => EvidenceRef::Trace(TraceId::from_bytes([n; 16])),
        _ => EvidenceRef::Blob(hash(n)),
    });
    let sources = members_128(|n| match n % 3 {
        0 => Key::Event(EventId::from_bytes([n; 16])),
        1 => Key::SourceCursor(text(SourceId::new, &format!("source {n}"))),
        _ => Key::Operation(OperationId::from_bytes([n; 32])),
    });
    let credentials = members_128(|n| text(CredentialRef::new, &format!("credential-{n}")));
    let spend_holds = members_128(|n| {
        let correlation = CorrelationId::from_bytes([n; 16]);
        Hold::new(
            correlation,
            Cost::from_billionths(u64::from(n)),
            at(u64::from(n)),
        )
    });
    let mut cases: Vec<(Record, Vec<u8>)> = vec![];
    for kind in RecordKind::ALL {
        let mut record = plain(kind);
        match &mut record {
            Record::Event(event) => {
                event.subjects.clone_from(&subjects);
                cases.push((record, stored(&subjects)));
            }
            Record::Subject(subject) => {
                subject.aliases.clone_from(&aliases);
                cases.push((record, stored(&aliases)));
            }
            Record::Link(link) => {
                link.evidence.clone_from(&evidence);
                cases.push((record, stored(&evidence)));
            }
            Record::Claim(claim) => {
                claim.evidence.clone_from(&evidence);
                cases.push((record, stored(&evidence)));
            }
            Record::Note(note) => {
                note.subjects.clone_from(&subjects);
                note.sources.clone_from(&sources);
                cases.push((record.clone(), stored(&subjects)));
                cases.push((record, stored(&sources)));
            }
            Record::TraceEntry(entry) => {
                entry.inputs.clone_from(&sources);
                cases.push((record, stored(&sources)));
            }
            Record::Spend(spend) => {
                spend.holds.clone_from(&spend_holds);
                cases.push((record, stored(&spend_holds)));
            }
            Record::Connection(connection) => {
                connection.credentials.clone_from(&credentials);
                cases.push((record, stored(&credentials)));
            }
            Record::Scope(_)
            | Record::Task(_)
            | Record::Wait(_)
            | Record::Operation(_)
            | Record::SourceCursor(_) => {}
        }
    }
    assert_eq!(
        cases.len(),
        6 + 1 + 1 + 1,
        "the nine lists of the thirteen kinds"
    );
    for (record, list) in cases {
        let kind = record.kind();
        assert_eq!(list[..2], [0x80, 0x01], "{kind:?}: 128 as a two-byte count");
        let body = encode(&record).expect("a record at the level encodes");
        assert!(holds(&body, &list), "{kind:?} holds its list whole");
        assert_eq!(decode(kind, &body), Ok(record), "{kind:?}");
    }
}

/// An id whose time and draw have their high bits set is its 16 bytes in a body and in a key.
#[test]
fn a_high_bit_id_is_its_bytes_in_a_body_and_a_key() {
    let raw = [
        0xff, 0xfe, 0xfd, 0xfc, 0xfb, 0xfa, 0x80, 0x81, 0x82, 0x83, 0x84, 0x85, 0x86, 0x87, 0x88,
        0xf9,
    ];
    let id: TaskId = minted(raw);
    let Record::Task(mut task) = plain(RecordKind::Task) else {
        unreachable!("plain(Task) is a task");
    };
    task.id = id;
    let task = Record::Task(task);
    let body = encode(&task).expect("a task at the level encodes");
    assert_eq!(body[1..17], raw);
    assert_eq!(decode(RecordKind::Task, &body), Ok(task));
    assert_eq!(Key::from_bytes(RecordKind::Task, &raw), Ok(Key::Task(id)));
    assert_eq!(Key::Task(id).to_bytes(), raw);
}

/// A `Subject` whose body is `len` bytes: aliases of `alias_len` bytes, each stored with a one-byte length, and
/// one alias of up to `alias_len + 1` bytes fill the room past the body with no alias.
fn subject_of_len(len: usize, alias_len: usize) -> Record {
    assert!(
        (1..127).contains(&alias_len),
        "an alias length takes one byte"
    );
    let Record::Subject(mut subject) = plain(RecordKind::Subject) else {
        unreachable!("plain(Subject) is a subject");
    };
    let empty = stored(&(1u64, &subject)).len();
    let width = alias_len + 1;
    let varint_len = |n: usize| stored(&n).len();
    let (full, rest) = (1..=3)
        .find_map(|count_len| {
            // The empty body holds a one-byte count of 0.
            let room = len - (empty - 1) - count_len;
            let (mut full, mut rest) = (room / width, room % width);
            if rest == 1 {
                (full, rest) = (full - 1, rest + width);
            }
            let aliases = full + usize::from(rest > 0);
            (varint_len(aliases) == count_len).then_some((full, rest))
        })
        .expect("a count of one to three bytes fits");
    subject.aliases = (0..full)
        .map(|_| text(Alias::new, &"a".repeat(alias_len)))
        .collect();
    if rest > 0 {
        subject
            .aliases
            .push(text(Alias::new, &"b".repeat(rest - 1)));
    }
    assert_eq!(
        stored(&(1u64, &subject)).len(),
        len,
        "the fixture fills {len} bytes"
    );
    Record::Subject(subject)
}

#[test]
fn a_body_at_its_bound_is_kept_and_one_past_it_is_too_large() {
    use super::MAX_BODY_LEN;
    assert_eq!(MAX_BODY_LEN, 1_048_576, "1 MiB");
    let at_bound = subject_of_len(MAX_BODY_LEN, 100);
    let body = encode(&at_bound).expect("a body at the bound encodes");
    assert_eq!(body.len(), MAX_BODY_LEN);
    assert!(
        body.capacity() <= MAX_BODY_LEN,
        "the output asks for no more than the bound: {}",
        body.capacity()
    );
    assert_eq!(decode(RecordKind::Subject, &body), Ok(at_bound));
    // The first alias of 126 bytes ends at byte 147, past the output's first 64 bytes and their double, so the
    // capacity becomes 147 and its thirteenth doubling, 1,204,224, exceeds the bound.
    let uneven = subject_of_len(MAX_BODY_LEN, 126);
    let body = encode(&uneven).expect("a body at the bound encodes");
    assert_eq!(body.len(), MAX_BODY_LEN);
    assert_eq!(body.capacity(), MAX_BODY_LEN);
    assert_eq!(decode(RecordKind::Subject, &body), Ok(uneven));
    let over = subject_of_len(MAX_BODY_LEN + 1, 100);
    assert_eq!(encode(&over), Err(FormError::TooLarge));
    let Record::Subject(r) = &over else {
        unreachable!("a subject");
    };
    assert_eq!(
        decode(RecordKind::Subject, &stored(&(1u64, r))),
        Err(FormError::TooLarge)
    );
}

/// A body of one-byte aliases at the bound decodes whole, and the same body cut inside its last field is
/// truncated after every alias is read. A count far past the bytes that follow is truncated too.
#[test]
fn dense_and_overcounted_lists_end_in_a_typed_refusal() {
    use super::MAX_BODY_LEN;
    let dense = subject_of_len(MAX_BODY_LEN, 1);
    let body = encode(&dense).expect("a body at the bound encodes");
    assert_eq!(decode(RecordKind::Subject, &body), Ok(dense));
    assert_eq!(
        decode(RecordKind::Subject, &body[..body.len() - 1]),
        Err(FormError::Truncated)
    );
    let plain_body = encode(&plain(RecordKind::Subject)).expect("a plain subject encodes");
    let overcounted = edited(
        RecordKind::Subject,
        plain,
        &plain_body[17..18],
        &stored(&u64::MAX),
    );
    assert_eq!(
        plain_body[17], 0,
        "the alias count follows the tag and the id"
    );
    assert_eq!(
        decode(RecordKind::Subject, &overcounted),
        Err(FormError::Truncated)
    );
}

#[test]
fn a_long_body_is_judged_to_its_last_byte() {
    use super::MAX_BODY_LEN;
    let kind = RecordKind::Subject;
    let record = subject_of_len(MAX_BODY_LEN - 1, 100);
    let body = encode(&record).expect("a body under the bound encodes");
    assert_eq!(decode(kind, &body), Ok(record));
    let followed = [&body[..], &[0]].concat();
    assert_eq!(decode(kind, &followed), Err(FormError::TrailingBytes));
    let end = body.len() - 3;
    assert_eq!(
        body[end..],
        [0xc8, 0x01, 0x01],
        "created_at, then schema_version"
    );
    let padded = [&body[..end], &[0xc8, 0x81, 0x00, 0x01]].concat();
    assert_eq!(padded.len(), MAX_BODY_LEN);
    assert_eq!(decode(kind, &padded), Err(FormError::NotCanonical));
    for at in [body.len() / 2, end - 40] {
        let mut changed = body.clone();
        changed[at] ^= 0x80;
        decodes_to_its_own_body(&format!("a long body, byte {at}"), kind, &changed);
    }
}

/// `decode` refuses by the first broken rule in its order: the tag's rules before the length, the length before
/// any field, trailing bytes before the tag comparison, and the tag comparison before the canonical check.
#[test]
fn decode_refuses_by_its_first_broken_rule() {
    use super::MAX_BODY_LEN;
    let kind = RecordKind::Note;
    let reader = SchemaVersion::INITIAL.get();
    let long = |tag: u8| [&[tag][..], &[0; MAX_BODY_LEN]].concat();
    assert_eq!(decode(kind, &long(0)), Err(FormError::ZeroTag));
    assert_eq!(decode(kind, &long(1)), Err(FormError::TooLarge));
    assert_eq!(
        decode(kind, &long(2)),
        Err(FormError::NewerThanReader {
            kind,
            stored: 2,
            reader
        })
    );
    assert_eq!(
        decode(kind, &[1; MAX_BODY_LEN + 1]),
        Err(FormError::TooLarge)
    );
    let body = encode(&plain(kind)).expect("a plain note encodes");
    let last = body.len() - 1;
    let later = replaced(&body, last, &[2]);
    let mismatch = FormError::TagMismatch {
        kind,
        tag: 1,
        body: 2,
    };
    assert_eq!(decode(kind, &later), Err(mismatch));
    assert_eq!(
        decode(kind, &[&later[..], &[0]].concat()),
        Err(FormError::TrailingBytes)
    );
    let padded = replaced(&later, 0, &[0x81, 0x00]);
    assert_eq!(decode(kind, &padded), Err(mismatch));
}

/// The bounded output takes single bytes up to the bound and refuses the next one without growing.
#[test]
fn the_bounded_output_refuses_the_byte_past_the_bound() {
    use super::{Bounded, MAX_BODY_LEN};
    use postcard::ser_flavors::Flavor;
    let mut output = Bounded {
        bytes: vec![0; MAX_BODY_LEN - 1],
        limit: MAX_BODY_LEN,
    };
    assert_eq!(output.try_push(7), Ok(()));
    assert_eq!(output.bytes.len(), MAX_BODY_LEN);
    assert_eq!(
        output.try_push(7),
        Err(postcard::Error::SerializeBufferFull)
    );
    assert_eq!(
        output.try_extend(&[7]),
        Err(postcard::Error::SerializeBufferFull)
    );
    assert_eq!(output.bytes.len(), MAX_BODY_LEN);
}

#[test]
fn the_bounded_output_grows_by_doubling_up_to_the_bound() {
    use super::{Bounded, MAX_BODY_LEN};
    use postcard::ser_flavors::Flavor;
    let mut output = Bounded::new(MAX_BODY_LEN);
    let (mut capacity, mut growths) = (0, vec![]);
    for len in 1..=300 {
        assert_eq!(output.try_push(7), Ok(()));
        if output.bytes.capacity() != capacity {
            capacity = output.bytes.capacity();
            growths.push((len, capacity));
        }
    }
    assert_eq!(growths, [(1, 64), (65, 128), (129, 256), (257, 512)]);
    assert_eq!(output.try_extend(&[7; 2000]), Ok(()));
    assert_eq!(output.bytes.capacity(), 2300, "a request past the double");
    while output.bytes.len() < MAX_BODY_LEN {
        let room = MAX_BODY_LEN - output.bytes.len();
        assert_eq!(output.try_extend(&[7; 4096][..room.min(4096)]), Ok(()));
        assert!(output.bytes.capacity() <= MAX_BODY_LEN);
    }
    assert_eq!(output.bytes.capacity(), MAX_BODY_LEN);
}

/// A label, a bounded text and a counter each read back their own JSON, a format with transparent newtype
/// structs, and a `SourceCursor` with a failure reads back its named fields.
#[test]
fn stored_wrappers_read_back_their_own_json() {
    fn round_trip<T>(value: &T)
    where
        T: serde::Serialize + serde::de::DeserializeOwned + PartialEq + core::fmt::Debug,
    {
        let json = serde_json::to_string(value).expect("a stored value writes as JSON");
        let read: T = serde_json::from_str(&json).expect("a stored value reads its own JSON");
        assert_eq!(&read, value, "{json}");
    }
    round_trip(&text(EventKind::new, "build.failed"));
    round_trip(&text(SourceId::new, "ci"));
    round_trip(&GoalVersion::new(3).expect("3 is above the start"));
    let Record::SourceCursor(cursor) = full(RecordKind::SourceCursor) else {
        unreachable!("full(SourceCursor) is a cursor");
    };
    round_trip(&cursor);
}

/// A stored `PortErrorKind` number past the last variant is refused, alone and inside a record.
#[test]
fn an_unknown_port_error_kind_is_refused() {
    assert_eq!(PORT_ERROR_KINDS.len(), 3, "3 is the first unused number");
    assert_eq!(whole::<PortErrorKind>(&[3]), Err(FormError::InvalidValue));
    let unknown = edited(
        RecordKind::SourceCursor,
        full,
        b"\x91\x03\x02\x04lost",
        b"\x91\x03\x03\x04lost",
    );
    assert_eq!(
        decode(RecordKind::SourceCursor, &unknown),
        Err(FormError::InvalidValue)
    );
}
