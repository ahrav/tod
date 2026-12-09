use super::{
    Alias, Authority, Budget, CancelRule, Claim, ClaimId, ClaimState, CommitId, CompartmentId,
    ContentHash, CorrelationId, Cost, DeliveryId, DeliveryKey, DestinationId, EffectKind, Event,
    EventId, EventKind, EventStatus, EvidenceRef, FencingToken, GoalVersion, InstructionVersion,
    IntakeFailure, Key, Link, LinkId, LinkKind, ModelVersion, Note, NoteId, Operation, OperationId,
    OperationState, Origin, PayloadRef, Position, Receipt, RunId, SchemaVersion, Scope, ScopeId,
    Serves, SourceCursor, SourceId, Statement, Subject, SubjectId, SubjectKind, Task, TaskId,
    TaskState, Timestamp, TraceEntry, TraceId, TraceKind, Trigger, Wait, WaitState, WorkerId,
};
use crate::port_error::{PortError, PortErrorKind};

const fn at(millis: u64) -> Timestamp {
    Timestamp::from_millis(millis)
}

fn common() -> (ScopeId, CompartmentId, Timestamp) {
    let scope = ScopeId::mint(at(1), 1).unwrap();
    (scope, CompartmentId::of(scope), at(100))
}

fn subject(draw: u128) -> SubjectId {
    SubjectId::mint(at(2), draw).unwrap()
}

fn task_id() -> TaskId {
    TaskId::mint(at(3), 1).unwrap()
}

#[test]
fn scope_builds_empty_and_full() {
    let (_, compartment, created_at) = common();
    let id = ScopeId::mint(at(1), 7).unwrap();
    let authority = Authority::empty().with_read(compartment);
    let budget = Budget::capped_at(Cost::from_billionths(5));
    let mut scope = Scope::new(id, authority.clone(), budget, compartment, created_at);
    let expected = Scope {
        id,
        parent: None,
        goal_version: GoalVersion::INITIAL,
        authority,
        budget,
        scope: id,
        compartment,
        created_at,
        schema_version: SchemaVersion::INITIAL,
    };
    assert_eq!(scope, expected);
    assert!(scope.is_well_formed());
    let parent = ScopeId::mint(at(0), 9).unwrap();
    scope.parent = Some(parent);
    assert_eq!(
        scope,
        Scope {
            parent: Some(parent),
            ..expected
        }
    );
    assert!(scope.is_well_formed());
}

#[test]
fn scope_check_refuses_a_scope_other_than_its_id() {
    let (other, compartment, created_at) = common();
    let id = ScopeId::mint(at(1), 7).unwrap();
    let mut scope = Scope::new(
        id,
        Authority::empty(),
        Budget::capped_at(Cost::from_billionths(0)),
        compartment,
        created_at,
    );
    scope.scope = other;
    assert!(!scope.is_well_formed());
}

#[test]
fn event_builds_empty_and_full() {
    let (scope, compartment, created_at) = common();
    let id = EventId::mint(at(4), 1).unwrap();
    let delivery_id = DeliveryId::new(
        SourceId::new("ci").unwrap(),
        DeliveryKey::new("d-1").unwrap(),
    );
    let kind = EventKind::new("build.failed").unwrap();
    let payload_hash = ContentHash::of(b"payload");
    let mut event = Event::new(
        id,
        delivery_id.clone(),
        kind.clone(),
        payload_hash,
        scope,
        compartment,
        created_at,
    );
    let expected = Event {
        id,
        delivery_id,
        subjects: Vec::new(),
        kind,
        payload_hash,
        status: EventStatus::Pending,
        task: None,
        correlation_id: None,
        scope,
        compartment,
        created_at,
        schema_version: SchemaVersion::INITIAL,
    };
    assert_eq!(event, expected);
    let correlation_id = CorrelationId::mint(at(5), 1).unwrap();
    event.subjects = vec![subject(1), subject(2)];
    event.task = Some(task_id());
    event.correlation_id = Some(correlation_id);
    assert_eq!(
        event,
        Event {
            subjects: vec![subject(1), subject(2)],
            task: Some(task_id()),
            correlation_id: Some(correlation_id),
            ..expected
        }
    );
}

#[test]
fn task_builds_empty_and_full() {
    let (scope, compartment, created_at) = common();
    let serves = Serves::Finding(subject(3));
    let mut task = Task::new(task_id(), serves, scope, compartment, created_at);
    let expected = Task {
        id: task_id(),
        parent_task: None,
        serves,
        lease_holder: None,
        fencing_token: FencingToken::INITIAL,
        state: TaskState::Pending,
        lease_expires_at: None,
        scope,
        compartment,
        created_at,
        schema_version: SchemaVersion::INITIAL,
    };
    assert_eq!(task, expected);
    assert!(task.is_well_formed());
    let parent = TaskId::mint(at(3), 2).unwrap();
    let holder = WorkerId::mint(at(6), 1).unwrap();
    task.parent_task = Some(parent);
    task.lease_holder = Some(holder);
    task.lease_expires_at = Some(at(30_100));
    assert_eq!(
        task,
        Task {
            parent_task: Some(parent),
            lease_holder: Some(holder),
            lease_expires_at: Some(at(30_100)),
            ..expected
        }
    );
    assert!(task.is_well_formed());
}

#[test]
fn task_check_refuses_half_a_lease() {
    let (scope, compartment, created_at) = common();
    let mut task = Task::new(task_id(), Serves::Goal, scope, compartment, created_at);
    task.lease_holder = Some(WorkerId::mint(at(6), 1).unwrap());
    assert!(!task.is_well_formed(), "a holder without an expiry");
    task.lease_holder = None;
    task.lease_expires_at = Some(at(30_100));
    assert!(!task.is_well_formed(), "an expiry without a holder");
}

#[test]
fn wait_builds_with_its_fields_in_place() {
    let (scope, compartment, created_at) = common();
    let correlation_id = CorrelationId::mint(at(5), 2).unwrap();
    let wait = Wait::new(
        correlation_id,
        task_id(),
        Trigger::CompletionEvent,
        at(900),
        CancelRule::WithTask,
        scope,
        compartment,
        created_at,
    );
    let expected = Wait {
        correlation_id,
        task: task_id(),
        trigger: Trigger::CompletionEvent,
        deadline: at(900),
        cancel_rule: CancelRule::WithTask,
        state: WaitState::Open,
        scope,
        compartment,
        created_at,
        schema_version: SchemaVersion::INITIAL,
    };
    assert_eq!(wait, expected);
}

#[test]
fn operation_builds_empty_and_full() {
    let (scope, compartment, created_at) = common();
    let destination = DestinationId::new("tracker").unwrap();
    let id = OperationId::derive(
        compartment,
        Serves::Goal,
        &EffectKind::new("comment").unwrap(),
        &destination,
    );
    let payload_hash = ContentHash::of(b"body");
    let mut operation = Operation::new(
        id,
        task_id(),
        payload_hash,
        destination.clone(),
        scope,
        compartment,
        created_at,
    );
    let expected = Operation {
        id,
        task: task_id(),
        payload_hash,
        receipt: None,
        state: OperationState::Intended,
        destination,
        scope,
        compartment,
        created_at,
        schema_version: SchemaVersion::INITIAL,
    };
    assert_eq!(operation, expected);
    let receipt = Receipt::new("item-42").unwrap();
    operation.receipt = Some(receipt.clone());
    assert_eq!(
        operation,
        Operation {
            receipt: Some(receipt),
            ..expected
        }
    );
}

#[test]
fn trace_entry_builds_empty_and_full() {
    let (scope, compartment, created_at) = common();
    let id = TraceId::mint(at(7), 1).unwrap();
    let run = RunId::mint(at(7), 2).unwrap();
    let kind = TraceKind::new("model.call").unwrap();
    let payload_ref = PayloadRef::Stored(ContentHash::of(b"trace"));
    let cost = Cost::from_billionths(1_500);
    let mut entry = TraceEntry::new(
        id,
        task_id(),
        run,
        kind.clone(),
        payload_ref.clone(),
        cost,
        scope,
        compartment,
        created_at,
    );
    let expected = TraceEntry {
        id,
        task: task_id(),
        run,
        kind,
        model_version: None,
        instruction_version: None,
        payload_ref,
        cost,
        scope,
        compartment,
        created_at,
        schema_version: SchemaVersion::INITIAL,
    };
    assert_eq!(entry, expected);
    let model = ModelVersion::new("model-7").unwrap();
    let instructions = InstructionVersion::new("v3").unwrap();
    entry.model_version = Some(model.clone());
    entry.instruction_version = Some(instructions.clone());
    assert_eq!(
        entry,
        TraceEntry {
            model_version: Some(model),
            instruction_version: Some(instructions),
            ..expected
        }
    );
}

#[test]
fn subject_builds_empty_and_full() {
    let (scope, compartment, created_at) = common();
    let kind = SubjectKind::new("finding").unwrap();
    let mut record = Subject::new(subject(4), kind.clone(), scope, compartment, created_at);
    let expected = Subject {
        id: subject(4),
        aliases: Vec::new(),
        kind,
        scope,
        compartment,
        created_at,
        schema_version: SchemaVersion::INITIAL,
    };
    assert_eq!(record, expected);
    let alias = Alias::new("flaky-login-test").unwrap();
    record.aliases = vec![alias.clone()];
    assert_eq!(
        record,
        Subject {
            aliases: vec![alias],
            ..expected
        }
    );
}

#[test]
fn link_builds_empty_and_full() {
    let (scope, compartment, created_at) = common();
    let id = LinkId::mint(at(8), 1).unwrap();
    let kind = LinkKind::new("caused_by").unwrap();
    let mut link = Link::new(
        id,
        subject(5),
        subject(6),
        kind.clone(),
        Origin::Extractor,
        scope,
        compartment,
        created_at,
    );
    let expected = Link {
        id,
        from: subject(5),
        to: subject(6),
        kind,
        origin: Origin::Extractor,
        evidence: Vec::new(),
        checked_commit: None,
        scope,
        compartment,
        created_at,
        schema_version: SchemaVersion::INITIAL,
    };
    assert_eq!(link, expected);
    let evidence = vec![
        EvidenceRef::Event(EventId::mint(at(4), 2).unwrap()),
        EvidenceRef::Blob(ContentHash::of(b"log")),
    ];
    let commit = CommitId::new("4e9cb65").unwrap();
    link.evidence = evidence.clone();
    link.checked_commit = Some(commit.clone());
    assert_eq!(
        link,
        Link {
            evidence,
            checked_commit: Some(commit),
            ..expected
        }
    );
}

#[test]
fn claim_builds_empty_and_full() {
    let (scope, compartment, created_at) = common();
    let id = ClaimId::mint(at(9), 1).unwrap();
    let statement = Statement::new("The login test fails on retry.").unwrap();
    let run = RunId::mint(at(7), 3).unwrap();
    let mut claim = Claim::new(
        id,
        subject(7),
        statement.clone(),
        run,
        true,
        scope,
        compartment,
        created_at,
    );
    let expected = Claim {
        id,
        subject: subject(7),
        statement,
        origin_run: run,
        evidence: Vec::new(),
        untrusted_origin: true,
        state: ClaimState::Claimed,
        scope,
        compartment,
        created_at,
        schema_version: SchemaVersion::INITIAL,
    };
    assert_eq!(claim, expected);
    let trusted = Claim::new(
        id,
        subject(7),
        expected.statement.clone(),
        run,
        false,
        scope,
        compartment,
        created_at,
    );
    assert!(!trusted.untrusted_origin);
    let evidence = vec![EvidenceRef::Trace(TraceId::mint(at(7), 4).unwrap())];
    claim.evidence = evidence.clone();
    assert_eq!(
        claim,
        Claim {
            evidence,
            ..expected
        }
    );
}

#[test]
fn source_cursor_builds_empty_and_full() {
    let (scope, compartment, created_at) = common();
    let source = SourceId::new("ci").unwrap();
    let mut cursor = SourceCursor::new(source.clone(), 60_000, scope, compartment, created_at);
    let expected = SourceCursor {
        source,
        position: Position::START,
        checked_at: None,
        last_failure: None,
        stale_after_ms: 60_000,
        scope,
        compartment,
        created_at,
        schema_version: SchemaVersion::INITIAL,
    };
    assert_eq!(cursor, expected);
    let failure = IntakeFailure::new(
        at(150),
        PortError::new(PortErrorKind::Unavailable, "timed out"),
    );
    cursor.checked_at = Some(at(140));
    cursor.last_failure = Some(failure.clone());
    assert_eq!(
        cursor,
        SourceCursor {
            checked_at: Some(at(140)),
            last_failure: Some(failure),
            ..expected
        }
    );
}

#[test]
fn note_builds_empty_and_full() {
    let (scope, compartment, created_at) = common();
    let id = NoteId::mint(at(10), 1).unwrap();
    let body = ContentHash::of(b"summary");
    let mut note = Note::new(id, body, scope, compartment, created_at);
    let expected = Note {
        id,
        subjects: Vec::new(),
        sources: Vec::new(),
        body,
        scope,
        compartment,
        created_at,
        schema_version: SchemaVersion::INITIAL,
    };
    assert_eq!(note, expected);
    let sources = vec![
        Key::Claim(ClaimId::mint(at(9), 2).unwrap()),
        Key::Note(NoteId::mint(at(10), 2).unwrap()),
    ];
    note.subjects = vec![subject(8)];
    note.sources = sources.clone();
    assert_eq!(
        note,
        Note {
            subjects: vec![subject(8)],
            sources,
            ..expected
        }
    );
}

#[test]
fn keys_order_by_kind_then_identity() {
    let (scope, compartment, _) = common();
    let operation = OperationId::derive(
        compartment,
        Serves::Goal,
        &EffectKind::new("comment").unwrap(),
        &DestinationId::new("tracker").unwrap(),
    );
    let late = at((1 << 48) - 1);
    let in_kind_order = vec![
        Key::Scope(ScopeId::mint(late, u128::MAX).unwrap()),
        Key::Event(EventId::mint(late, 0).unwrap()),
        Key::Task(TaskId::mint(late, 0).unwrap()),
        Key::Wait(CorrelationId::mint(late, 0).unwrap()),
        Key::Operation(operation),
        Key::TraceEntry(TraceId::mint(late, 0).unwrap()),
        Key::Subject(SubjectId::mint(late, 0).unwrap()),
        Key::Link(LinkId::mint(late, 0).unwrap()),
        Key::Claim(ClaimId::mint(late, 0).unwrap()),
        Key::SourceCursor(SourceId::new("zz").unwrap()),
        Key::Note(NoteId::mint(at(0), 0).unwrap()),
    ];
    let mut sorted = in_kind_order.clone();
    sorted.reverse();
    sorted.sort();
    assert_eq!(sorted, in_kind_order);
    assert!(Key::Scope(scope) < Key::Scope(ScopeId::mint(at(2), 0).unwrap()));
    assert!(
        Key::SourceCursor(SourceId::new("a").unwrap())
            < Key::SourceCursor(SourceId::new("b").unwrap())
    );
}
