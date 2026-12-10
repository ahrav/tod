//! The goldens pin the level 1 stored-form bytes. A golden changes only beside an entry of `docs/DECISIONS.md`
//! that says why.

use super::{FormError, decode, encode, whole};
use crate::port_error::{PortError, PortErrorKind};
use crate::ports::record_store::{Record, RecordKind};
use crate::records::{
    Alias, Authority, Budget, CancelRule, Claim, ClaimId, ClaimState, CommitId, CompartmentId,
    ContentHash, CorrelationId, Cost, DeliveryId, DeliveryKey, DestinationId, EffectKind, Event,
    EventId, EventKind, EventStatus, EvidenceRef, FencingToken, GoalVersion, InstructionVersion,
    IntakeFailure, Key, Link, LinkId, LinkKind, Locator, ModelVersion, Note, NoteId, Operation,
    OperationId, OperationState, Origin, PayloadRef, Position, Receipt, RunId, SchemaVersion,
    Scope, ScopeId, Serves, SourceCursor, SourceId, Statement, Subject, SubjectId, SubjectKind,
    Task, TaskId, TaskState, Timestamp, TraceEntry, TraceId, TraceKind, Trigger, Wait, WaitState,
    WorkerId,
};

fn hex(text: &str) -> Vec<u8> {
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
fn operation_id() -> OperationId {
    OperationId::from_bytes(*b"Operation id, 32 bytes, 00000017")
}

fn hash(byte: u8) -> ContentHash {
    let bytes: [u8; 32] = core::array::from_fn(|i| byte.wrapping_add(i as u8));
    let hash: ContentHash = whole(&bytes).expect("a hash is any 32 bytes");
    assert_eq!(hash.as_bytes(), &bytes);
    hash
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
        }
        Record::Event(event) => {
            event.subjects = vec![other_subject(), subject_id()];
            event.status = EventStatus::Handled;
            event.task = Some(task_id());
            event.correlation_id = Some(correlation());
        }
        Record::Task(task) => {
            task.parent_task = Some(parent_task());
            task.serves = Serves::Finding(subject_id());
            task.lease_holder = Some(worker_id());
            task.fencing_token = FencingToken::new(4).unwrap();
            task.state = TaskState::Running;
            task.lease_expires_at = Some(at(300));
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
        }
        Record::Note(note) => {
            note.subjects = vec![subject_id(), other_subject()];
            note.sources = vec![
                Key::Event(event_id()),
                Key::SourceCursor(text(SourceId::new, "ci")),
            ];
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
    scope_plain: Scope, plain, "0153636f7065206964203030303030303100010000ac0253636f706520696420\
        30303030303031436f6d706172746d656e742030303033c80101";
    scope_full: Scope, full, "0153636f706520696420303030303030310153636f7065206964203030303030\
        30320302436f6d706172746d656e742030303033436f6d706172746d656e7420\
        3030303402046d61696c07747261636b6572ac0253636f706520696420303030\
        30303031436f6d706172746d656e742030303033c80101";
    event_plain: Event, plain, "014576656e7420696420303030303030350263690572756e2d37000c6275696c\
        642e6661696c6564101112131415161718191a1b1c1d1e1f2021222324252627\
        28292a2b2c2d2e2f00000053636f70652069642030303030303031436f6d7061\
        72746d656e742030303033c80101";
    event_full: Event, full, "014576656e7420696420303030303030350263690572756e2d37025375626a65\
        63742069642030303031325375626a6563742069642030303031310c6275696c\
        642e6661696c6564101112131415161718191a1b1c1d1e1f2021222324252627\
        28292a2b2c2d2e2f01015461736b20696420303030303030303601436f727265\
        6c6174696f6e203030303853636f70652069642030303030303031436f6d7061\
        72746d656e742030303033c80101";
    task_plain: Task, plain, "015461736b20696420303030303030303600000000000053636f706520696420\
        30303030303031436f6d706172746d656e742030303033c80101";
    task_full: Task, full, "015461736b206964203030303030303036015461736b20696420303030303030\
        3037015375626a65637420696420303030313101576f726b6572206964203030\
        30303135040101ac0253636f70652069642030303030303031436f6d70617274\
        6d656e742030303033c80101";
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
    trace_entry_plain: TraceEntry, plain, "01547261636520696420303030303030395461736b2069642030303030303030\
        3652756e20696420303030303030303130077265717565737400000030313233\
        3435363738393a3b3c3d3e3f404142434445464748494a4b4c4d4e4f0753636f\
        70652069642030303030303031436f6d706172746d656e742030303033c80101";
    trace_entry_full: TraceEntry, full, "01547261636520696420303030303030395461736b2069642030303030303030\
        3652756e20696420303030303030303130077265717565737401076d6f64656c\
        2d32010762726965662d3301076d61696c3a3432606162636465666768696a6b\
        6c6d6e6f707172737475767778797a7b7c7d7e7f0753636f7065206964203030\
        3030303031436f6d706172746d656e742030303033c80101";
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
    source_cursor_plain: SourceCursor, plain, "01026369000000e0d40353636f70652069642030303030303031436f6d706172\
        746d656e742030303033c80101";
    source_cursor_full: SourceCursor, full, "010263690901900301910302046c6f7374e0d40353636f706520696420303030\
        30303031436f6d706172746d656e742030303033c80101";
    note_plain: Note, plain, "014e6f74652069642030303030303031360000404142434445464748494a4b4c\
        4d4e4f505152535455565758595a5b5c5d5e5f53636f70652069642030303030\
        303031436f6d706172746d656e742030303033c80101";
    note_full: Note, full, "014e6f7465206964203030303030303136025375626a65637420696420303030\
        31315375626a65637420696420303030313202014576656e7420696420303030\
        3030303509026369404142434445464748494a4b4c4d4e4f5051525354555657\
        58595a5b5c5d5e5f53636f70652069642030303030303031436f6d706172746d\
        656e742030303033c80101";
}

#[test]
fn every_shape_of_every_kind_has_a_golden() {
    assert_eq!(GOLDENS.len(), 21);
    for kind in RecordKind::ALL {
        let shapes: Vec<&str> = GOLDENS
            .iter()
            .filter(|(of, _, _)| *of == kind)
            .map(|(_, shape, _)| *shape)
            .collect();
        let expected = if kind == RecordKind::Wait {
            vec!["plain"]
        } else {
            vec!["plain", "full"]
        };
        assert_eq!(shapes, expected, "{kind:?}");
        assert!(options(&plain(kind)).iter().all(|set| !set), "{kind:?}");
        if kind != RecordKind::Wait {
            assert!(options(&full(kind)).iter().all(|set| *set), "{kind:?}");
            assert!(lists(&full(kind)).iter().all(|len| *len == 2), "{kind:?}");
        }
        assert!(lists(&plain(kind)).iter().all(|len| *len == 0), "{kind:?}");
    }
}

/// The full `Scope` golden, one literal for each field in field order, per the wire format of
/// <https://postcard.rs/wire/1.1/spec.html>.
#[test]
fn scope_golden_by_hand() {
    let fields: [&[u8]; 10] = [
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
        &[0xac, 0x02],       // budget.cap: 300 as a two-byte varint
        b"Scope id 0000001", // scope
        b"Compartment 0003", // compartment
        &[0xc8, 0x01],       // created_at: 200
        &[1],                // schema_version
    ];
    assert_eq!(encode(&full(RecordKind::Scope)), Ok(fields.concat()));
}

/// The full `SourceCursor` golden, one literal for each field in field order: a position, an optional time and
/// a port error, which appear in no other hand-written golden.
#[test]
fn source_cursor_golden_by_hand() {
    let fields: [&[u8]; 10] = [
        &[1],                                            // tag
        &[2, b'c', b'i'],                                // source: a bounded text with its length
        &[9],                                            // position: a varint
        &[1, 0x90, 0x03],                                // checked_at: Some(400)
        &[&[1, 0x91, 0x03, 2, 4][..], b"lost"].concat(), // last_failure: Some, at 401, OutcomeUnknown, detail
        &[0xe0, 0xd4, 0x03], // stale_after_ms: 60000 as a three-byte varint
        b"Scope id 0000001", // scope
        b"Compartment 0003", // compartment
        &[0xc8, 0x01],       // created_at
        &[1],                // schema_version
    ];
    assert_eq!(encode(&full(RecordKind::SourceCursor)), Ok(fields.concat()));
}

/// The full `Event` golden, one literal for each field in field order.
#[test]
fn event_golden_by_hand() {
    let hash: Vec<u8> = (0x10..0x30).collect();
    let fields: [&[u8]; 13] = [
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
    assert_eq!(encode(&full(RecordKind::Event)), Ok(fields.concat()));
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
/// added variant fails the build until it has a golden.
macro_rules! variants {
    ($test:ident: $ty:ty { $($value:expr => $pattern:pat => $hex:literal,)+ }) => {
        #[test]
        fn $test() {
            fn golden(value: &$ty) -> &'static str {
                match value {
                    $($pattern => $hex,)+
                }
            }
            for value in [$($value),+] {
                bare(&value, golden(&value));
            }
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
    ];
    assert_eq!(goldens.map(|(kind, _)| kind), RecordKind::ALL);
    for (kind, golden) in goldens {
        let key = plain(kind).key();
        assert_eq!(key.to_bytes(), hex(golden), "{kind:?}");
        assert_eq!(Key::from_bytes(kind, &hex(golden)), Ok(key));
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
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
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

    fn id<T: serde::de::DeserializeOwned>(&mut self) -> T {
        whole(&self.bytes::<16>()).expect("an id is any 16 bytes")
    }

    fn hash(&mut self) -> ContentHash {
        let bytes = self.bytes::<32>();
        let hash: ContentHash = whole(&bytes).expect("a hash is any 32 bytes");
        assert_eq!(hash.as_bytes(), &bytes);
        hash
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
        let goal = if self.below(4) == 0 {
            100 + self.below(200)
        } else {
            1 + self.below(12)
        };
        let mut out = String::new();
        while (out.len() as u64) < goal {
            out.push(self.pick(&['a', 'Z', ' ', '\n', '\0', '\u{e9}', '\u{20ac}', '\u{1f600}']));
        }
        while out.len() > max {
            out.pop();
        }
        text(make, &out)
    }

    fn list<T>(&mut self, mut draw: impl FnMut(&mut Self) -> T) -> Vec<T> {
        (0..self.below(4)).map(|_| draw(self)).collect()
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
            RecordKind::Scope => Key::Scope(self.id()),
            RecordKind::Event => Key::Event(self.id()),
            RecordKind::Task => Key::Task(self.id()),
            RecordKind::Wait => Key::Wait(self.id()),
            RecordKind::Operation => Key::Operation(OperationId::from_bytes(self.bytes())),
            RecordKind::TraceEntry => Key::TraceEntry(self.id()),
            RecordKind::Subject => Key::Subject(self.id()),
            RecordKind::Link => Key::Link(self.id()),
            RecordKind::Claim => Key::Claim(self.id()),
            RecordKind::SourceCursor => {
                Key::SourceCursor(self.text(SourceId::MAX_LEN, SourceId::new))
            }
            RecordKind::Note => Key::Note(self.id()),
        }
    }
}

/// A record of `kind` drawn from `seed`. Optional field `j` of a kind is set when bit `j` of the seed is 1, so
/// over the seeds 0 to 63 each optional field is set in some records and empty in others.
fn seeded(kind: RecordKind, seed: u64) -> Record {
    let mut d = Draws(seed);
    let set = |bit: u32| (seed >> bit) & 1 == 1;
    let (scope, compartment, created) = (d.id(), CompartmentId::of(d.id()), at(d.number()));
    let version = SchemaVersion::INITIAL;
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
                scope,
                compartment,
                created_at: created,
                schema_version: version,
            })
        }
        RecordKind::Event => Record::Event(Event {
            id: d.id(),
            delivery_id: DeliveryId::new(
                d.text(SourceId::MAX_LEN, SourceId::new),
                d.text(DeliveryKey::MAX_LEN, DeliveryKey::new),
            ),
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
            position: whole(&postcard::to_allocvec(&d.number()).unwrap()).unwrap(),
            checked_at: set(0).then(|| at(d.number())),
            last_failure: set(1).then(|| {
                let kind = d.pick(&[
                    PortErrorKind::Unavailable,
                    PortErrorKind::Refused,
                    PortErrorKind::OutcomeUnknown,
                ]);
                let detail: String = d.text(Statement::MAX_LEN, Statement::new).as_str().into();
                IntakeFailure::new(at(d.number()), PortError::new(kind, &detail))
            }),
            stale_after_ms: d.number(),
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
    }
}

/// Whether each optional field of `record` is set, in field order. Each pattern names every field, so a field
/// added to a record fails the build here until it is listed.
fn options(record: &Record) -> Vec<bool> {
    match record {
        Record::Scope(Scope {
            id: _,
            parent,
            goal_version: _,
            authority: _,
            budget: _,
            scope: _,
            compartment: _,
            created_at: _,
            schema_version: _,
        }) => vec![parent.is_some()],
        Record::Event(Event {
            id: _,
            delivery_id: _,
            subjects: _,
            kind: _,
            payload_hash: _,
            status: _,
            task,
            correlation_id,
            scope: _,
            compartment: _,
            created_at: _,
            schema_version: _,
        }) => vec![task.is_some(), correlation_id.is_some()],
        Record::Task(Task {
            id: _,
            parent_task,
            serves: _,
            lease_holder,
            fencing_token: _,
            state: _,
            lease_expires_at,
            scope: _,
            compartment: _,
            created_at: _,
            schema_version: _,
        }) => vec![
            parent_task.is_some(),
            lease_holder.is_some(),
            lease_expires_at.is_some(),
        ],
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
        }) => vec![],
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
        }) => vec![receipt.is_some()],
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
        }) => vec![model_version.is_some(), instruction_version.is_some()],
        Record::Subject(Subject {
            id: _,
            aliases: _,
            kind: _,
            scope: _,
            compartment: _,
            created_at: _,
            schema_version: _,
        }) => vec![],
        Record::Link(Link {
            id: _,
            from: _,
            to: _,
            kind: _,
            origin: _,
            evidence: _,
            checked_commit,
            scope: _,
            compartment: _,
            created_at: _,
            schema_version: _,
        }) => vec![checked_commit.is_some()],
        Record::Claim(Claim {
            id: _,
            subject: _,
            statement: _,
            origin_run: _,
            evidence: _,
            untrusted_origin: _,
            state: _,
            scope: _,
            compartment: _,
            created_at: _,
            schema_version: _,
        }) => vec![],
        Record::SourceCursor(SourceCursor {
            source: _,
            position: _,
            checked_at,
            last_failure,
            stale_after_ms: _,
            scope: _,
            compartment: _,
            created_at: _,
            schema_version: _,
        }) => vec![checked_at.is_some(), last_failure.is_some()],
        Record::Note(Note {
            id: _,
            subjects: _,
            sources: _,
            body: _,
            scope: _,
            compartment: _,
            created_at: _,
            schema_version: _,
        }) => vec![],
    }
}

/// The length of each list of `record`, with an `Authority`'s two sets counted as lists.
fn lists(record: &Record) -> Vec<usize> {
    match record {
        Record::Scope(r) => {
            let authority = stored(&r.authority);
            let reads = authority[0] as usize;
            vec![reads, authority[1 + 16 * reads] as usize]
        }
        Record::Event(r) => vec![r.subjects.len()],
        Record::Subject(r) => vec![r.aliases.len()],
        Record::Link(r) => vec![r.evidence.len()],
        Record::Claim(r) => vec![r.evidence.len()],
        Record::Note(r) => vec![r.subjects.len(), r.sources.len()],
        Record::Task(_)
        | Record::Wait(_)
        | Record::Operation(_)
        | Record::TraceEntry(_)
        | Record::SourceCursor(_) => vec![],
    }
}

#[test]
fn seeded_records_round_trip() {
    for kind in RecordKind::ALL {
        let mut seen = vec![];
        for seed in SEEDS {
            let record = seeded(kind, seed);
            let bytes = encode(&record).unwrap();
            assert_eq!(encode(&record), Ok(bytes.clone()), "{kind:?} seed {seed}");
            assert_eq!(
                decode(kind, &bytes),
                Ok(record.clone()),
                "{kind:?} seed {seed}"
            );
            seen.push(options(&record));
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
    let bytes = postcard::to_allocvec(&forward).unwrap();
    assert_eq!(postcard::to_allocvec(&backward).unwrap(), bytes);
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
    for (kind, body) in golden_bodies() {
        assert_eq!(
            decode(kind, &replaced(&body, 0, &[0])),
            Err(FormError::ZeroTag)
        );
    }
}

#[test]
fn a_tag_above_the_level_is_newer_than_the_reader() {
    let reader = SchemaVersion::INITIAL.get();
    for kind in RecordKind::ALL {
        for bytes in [&[2][..], &[2, 0xff], &[2, 0, 0]] {
            let newer = decode(kind, bytes);
            let refused = FormError::NewerThanReader {
                kind,
                stored: 2,
                reader,
            };
            assert_eq!(newer, Err(refused), "the tag is read before the body");
        }
    }
    for (kind, body) in golden_bodies() {
        for stored in [2, 128, u64::MAX] {
            let tag = postcard::to_allocvec(&stored).unwrap();
            let newer = decode(kind, &replaced(&body, 0, &tag));
            assert_eq!(
                newer,
                Err(FormError::NewerThanReader {
                    kind,
                    stored,
                    reader
                })
            );
        }
    }
}

#[test]
fn a_tag_unequal_to_the_body_version_is_refused() {
    for (kind, body) in golden_bodies() {
        let last = body.len() - 1;
        assert_eq!(body[last], 1, "schema_version is the last field");
        let later = decode(kind, &replaced(&body, last, &[2]));
        assert_eq!(
            later,
            Err(FormError::TagMismatch {
                kind,
                tag: 1,
                body: 2
            })
        );
        let far = decode(kind, &replaced(&body, last, &[0xac, 0x02]));
        assert_eq!(
            far,
            Err(FormError::TagMismatch {
                kind,
                tag: 1,
                body: 300
            })
        );
        assert_eq!(
            decode(kind, &replaced(&body, last, &[0])),
            Err(FormError::InvalidValue)
        );
    }
}

#[test]
fn one_trailing_byte_is_refused() {
    for (kind, body) in golden_bodies() {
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
        for version in [2, 3, u64::MAX] {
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
            }
            assert_eq!(
                encode(&record),
                Err(FormError::NotCurrent { kind, version })
            );
        }
    }
}

fn stored<T: serde::Serialize + ?Sized>(value: &T) -> Vec<u8> {
    postcard::to_allocvec(value).unwrap()
}

#[test]
fn each_text_type_refuses_an_invalid_value_beside_one_at_its_bound() {
    macro_rules! bounded {
        ($($name:ident),+) => {$(
            let longest = "x".repeat($name::MAX_LEN);
            assert_eq!(whole::<$name>(&stored(&longest)), Ok(text($name::new, &longest)));
            for refused in [String::new(), "x".repeat($name::MAX_LEN + 1)] {
                assert_eq!(whole::<$name>(&stored(&refused)), Err(FormError::InvalidValue));
            }
        )+};
    }
    macro_rules! labels {
        ($($name:ident),+) => {$(
            bounded!($name);
            for refused in ["Finding", "a b", "caf\u{e9}"] {
                assert_eq!(whole::<$name>(&stored(refused)), Err(FormError::InvalidValue));
            }
        )+};
    }
    labels!(EventKind, TraceKind, SubjectKind, LinkKind, EffectKind);
    bounded!(
        SourceId,
        DeliveryKey,
        DestinationId,
        ModelVersion,
        InstructionVersion
    );
    bounded!(CommitId, Alias, Receipt, Locator, Statement);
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
    for kind in [
        PortErrorKind::Unavailable,
        PortErrorKind::Refused,
        PortErrorKind::OutcomeUnknown,
    ] {
        let longest = "\u{e9}".repeat(PortError::MAX_DETAIL_LEN / 2);
        let at_bound = whole::<PortError>(&stored(&(kind, &longest)));
        assert_eq!(at_bound, Ok(PortError::new(kind, &longest)));
        assert_eq!(
            whole::<PortError>(&stored(&(kind, ""))),
            Ok(PortError::new(kind, ""))
        );
        let over = format!("{longest}x");
        let refused = whole::<PortError>(&stored(&(kind, &over)));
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

/// The golden body of `kind` with the first copy of `old` replaced by `new`.
fn edited(kind: RecordKind, shape: fn(RecordKind) -> Record, old: &[u8], new: &[u8]) -> Vec<u8> {
    let body = encode(&shape(kind)).unwrap();
    let at = body
        .windows(old.len())
        .position(|window| window == old)
        .expect("the golden holds the bytes");
    [&body[..at], new, &body[at + old.len()..]].concat()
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
fn a_body_under_another_kind_or_random_bytes_never_panics() {
    for (golden_kind, body) in golden_bodies() {
        for kind in RecordKind::ALL
            .into_iter()
            .filter(|kind| *kind != golden_kind)
        {
            if let Ok(record) = decode(kind, &body) {
                assert_eq!(record.kind(), kind);
                assert_eq!(encode(&record), Ok(body.clone()));
            }
        }
    }
    for seed in SEEDS {
        let mut d = Draws(seed);
        for kind in RecordKind::ALL {
            let len = d.below(300) as usize;
            let random: Vec<u8> = (0..len).map(|_| d.next() as u8).collect();
            let tagged = [&[1][..], &random].concat();
            let (kind_of, mut body) = golden_bodies()
                .nth(d.below(GOLDENS.len() as u64) as usize)
                .unwrap();
            let at = d.below(body.len() as u64) as usize;
            body[at] ^= 1 << d.below(8);
            for bytes in [&random, &tagged, &body] {
                if let Ok(record) = decode(kind, bytes) {
                    assert_eq!(
                        encode(&record).as_ref(),
                        Ok(bytes),
                        "{kind:?} from {kind_of:?}"
                    );
                }
            }
        }
    }
}

/// A key of `kind` drawn from `d`. The second key of a pair keeps a drawn prefix of the first key's id, so pairs
/// that differ only in a low byte occur.
fn key_pair(kind: RecordKind, d: &mut Draws) -> (Key, Key) {
    let first: [u8; 32] = d.bytes();
    let mut second: [u8; 32] = d.bytes();
    let len = if kind == RecordKind::Operation {
        32
    } else {
        16
    };
    let shared = d.below(len) as usize;
    second[..shared].copy_from_slice(&first[..shared]);
    let make = |bytes: &[u8; 32]| match kind {
        RecordKind::Operation => Key::Operation(OperationId::from_bytes(*bytes)),
        RecordKind::SourceCursor => {
            let len = 1 + bytes[0] as usize % 4;
            let source: String = bytes[1..=len]
                .iter()
                .map(|b| ['a', 'b', '\u{e9}'][*b as usize % 3])
                .collect();
            Key::SourceCursor(text(SourceId::new, &source))
        }
        _ => Key::from_bytes(kind, &bytes[..16]).unwrap(),
    };
    (make(&first), make(&second))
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
    for seed in SEEDS {
        let mut d = Draws(seed);
        for kind in RecordKind::ALL {
            let (left, right) = key_pair(kind, &mut d);
            for (a, b) in [(&left, &right), (&right, &left), (&left, &left)] {
                assert_eq!(a.to_bytes().cmp(&b.to_bytes()), a.cmp(b), "{a:?} {b:?}");
                assert_eq!(Key::from_bytes(kind, &a.to_bytes()).as_ref(), Ok(a));
            }
        }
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
        let mut d = Draws(seed);
        let id = DeliveryId::new(
            d.text(SourceId::MAX_LEN, SourceId::new),
            d.text(DeliveryKey::MAX_LEN, DeliveryKey::new),
        );
        assert_eq!(id.to_bytes(), stored(&id), "seed {seed}");
        assert_eq!(whole::<DeliveryId>(&id.to_bytes()), Ok(id));
    }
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
        (
            FormError::Malformed,
            "a field holds bytes that encode no value",
        ),
        (
            FormError::InvalidValue,
            "a field holds a value its type refuses",
        ),
        (
            FormError::NotCanonical,
            "the body differs from the record's own body",
        ),
        (
            FormError::NotCurrent { kind, version: 2 },
            "the Event record is at schema version 2, off the form level",
        ),
        (FormError::NotAKey(kind), "the bytes are no Event key"),
    ];
    for (error, text) in texts {
        assert_eq!(error.to_string(), text);
    }
}
