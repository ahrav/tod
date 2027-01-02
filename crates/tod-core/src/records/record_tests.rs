use super::{
    Alias, AliasSet, Authority, Budget, CancelRule, Cause, Claim, ClaimId, ClaimState, CommitId,
    CompartmentId, Component, ComponentName, ComponentVersion, Connection, ConnectionId,
    ConnectionState, ContentHash, CorrelationId, Cost, DeliveredBy, DeliveryId, DeliveryKey,
    DestinationId, EffectKind, Event, EventId, EventKind, EventStatus, EvidenceRef, FaultClass,
    FaultCode, FencingToken, GoalVersion, Hold, InstructionVersion, IntakeFailure, Key, Link,
    LinkId, LinkKind, Locator, ModelVersion, Note, NoteId, Operation, OperationId, OperationState,
    Origin, Outcome, PayloadRef, Position, Purpose, Receipt, RunId, SchemaVersion, Scope, ScopeId,
    ScopeName, ScopeState, Serves, SourceCursor, SourceId, Spend, Statement, Subject, SubjectId,
    SubjectKind, Task, TaskId, TaskState, Timestamp, TraceEntry, TraceId, TraceKind, Trigger, Wait,
    WaitState, WorkerId,
};
use crate::port_error::{PortError, PortErrorKind};

const fn at(millis: u64) -> Timestamp {
    Timestamp::from_millis(millis)
}

fn common() -> (ScopeId, CompartmentId, Timestamp) {
    let scope = ScopeId::mint(at(1), 1).unwrap();
    let bound = ScopeId::mint(at(1), 2).unwrap();
    (scope, CompartmentId::of(bound), at(100))
}

fn subject(draw: u128) -> SubjectId {
    SubjectId::mint(at(2), draw).unwrap()
}

fn task_id() -> TaskId {
    TaskId::mint(at(3), 1).unwrap()
}

fn granting() -> Authority {
    let elsewhere = CompartmentId::of(ScopeId::mint(at(1), 3).unwrap());
    Authority::empty()
        .with_read(elsewhere)
        .with_publish(DestinationId::new("tracker").unwrap())
}

#[test]
fn scope_builds_empty_and_full() {
    let (_, compartment, created_at) = common();
    let id = ScopeId::mint(at(1), 7).unwrap();
    let elsewhere = CompartmentId::of(ScopeId::mint(at(1), 3).unwrap());
    let authority = Authority::empty()
        .with_read(elsewhere)
        .with_publish(DestinationId::new("tracker").unwrap());
    let budget = Budget::capped_at(Cost::from_billionths(5));
    let mut scope = Scope::new(id, authority.clone(), budget, compartment, created_at);
    let expected = Scope {
        id,
        parent: None,
        goal_version: GoalVersion::INITIAL,
        authority,
        budget,
        name: ScopeName::of(id),
        aliases: AliasSet::empty(),
        purpose: None,
        state: ScopeState::Active,
        paused_at: None,
        scope: id,
        compartment,
        created_at,
        schema_version: SchemaVersion::INITIAL,
    };
    assert_eq!(scope, expected);
    assert!(scope.is_well_formed());
    let bare = Scope::new(id, Authority::empty(), budget, compartment, created_at);
    assert_eq!(bare.authority, Authority::empty());
    let bare_expected = Scope {
        id,
        parent: None,
        goal_version: GoalVersion::INITIAL,
        authority: Authority::empty(),
        budget,
        name: ScopeName::of(id),
        aliases: AliasSet::empty(),
        purpose: None,
        state: ScopeState::Active,
        paused_at: None,
        scope: id,
        compartment,
        created_at,
        schema_version: SchemaVersion::INITIAL,
    };
    assert_eq!(bare, bare_expected);
    let parent = ScopeId::mint(at(0), 9).unwrap();
    scope.parent = Some(parent);
    assert_eq!(scope.parent, Some(parent));
    assert!(scope.is_well_formed());
}

/// The four fields grant nothing: a scope with each set and `Archived` is well-formed.
#[test]
fn a_full_archived_scope_is_well_formed() {
    let (other, compartment, created_at) = common();
    let id = ScopeId::mint(at(1), 7).unwrap();
    let budget = Budget::capped_at(Cost::from_billionths(5));
    let built = Scope::new(id, Authority::empty(), budget, compartment, created_at);
    let scope = Scope {
        parent: Some(ScopeId::mint(at(0), 9).unwrap()),
        name: ScopeName::new("builds").unwrap(),
        aliases: AliasSet::new([Alias::new("CI").unwrap(), Alias::new("nightly").unwrap()])
            .unwrap(),
        purpose: Some(Purpose::new("Keep the build green.").unwrap()),
        state: ScopeState::Archived,
        ..built.clone()
    };
    assert!(scope.is_well_formed());
    let default_name = ScopeName::of(id);
    let named_twice = ["builds", default_name.as_str()].map(|text| Alias::new(text).unwrap());
    for setting in 0..16u8 {
        for parent in [None, Some(ScopeId::mint(at(0), 9).unwrap())] {
            for (own, well_formed) in [(id, true), (other, false)] {
                let mut scope = Scope {
                    parent,
                    scope: own,
                    ..built.clone()
                };
                if setting & 1 != 0 {
                    scope.name = ScopeName::new("builds").unwrap();
                }
                if setting & 2 != 0 {
                    scope.aliases = AliasSet::new(named_twice.clone()).unwrap();
                }
                if setting & 4 != 0 {
                    scope.purpose = Some(Purpose::new("Keep the build green.").unwrap());
                }
                if setting & 8 != 0 {
                    scope.state = ScopeState::Archived;
                }
                assert_eq!(
                    scope.is_well_formed(),
                    well_formed,
                    "setting {setting:#06b} under {parent:?} with scope {own:?}"
                );
                scope.authority = granting();
                assert_eq!(
                    scope.is_well_formed(),
                    well_formed,
                    "setting {setting:#06b} under {parent:?} with scope {own:?} and a grant"
                );
            }
        }
    }
}

#[test]
fn scope_check_refuses_a_scope_other_than_its_id() {
    let (other, compartment, created_at) = common();
    let id = ScopeId::mint(at(1), 7).unwrap();
    let parent = ScopeId::mint(at(0), 9).unwrap();
    let root = Scope::new(
        id,
        Authority::empty(),
        Budget::capped_at(Cost::from_billionths(0)),
        compartment,
        created_at,
    );
    let expected = Scope {
        id,
        parent: None,
        goal_version: GoalVersion::INITIAL,
        authority: Authority::empty(),
        budget: Budget::capped_at(Cost::from_billionths(0)),
        name: ScopeName::of(id),
        aliases: AliasSet::empty(),
        purpose: None,
        state: ScopeState::Active,
        paused_at: None,
        scope: id,
        compartment,
        created_at,
        schema_version: SchemaVersion::INITIAL,
    };
    assert_eq!(root, expected);
    let later = ScopeId::mint(at(2), 0).unwrap();
    for wrong in [other, later, compartment.scope()] {
        assert_ne!(wrong, id);
        for parent in [None, Some(parent)] {
            let scope = Scope {
                parent,
                scope: wrong,
                ..root.clone()
            };
            assert!(!scope.is_well_formed(), "scope {wrong:?} under {parent:?}");
            let grants = Scope {
                authority: granting(),
                ..scope
            };
            assert!(
                !grants.is_well_formed(),
                "scope {wrong:?} under {parent:?} with a grant"
            );
        }
    }
    let delegated = Scope {
        parent: Some(parent),
        ..root.clone()
    };
    assert!(delegated.is_well_formed());
    let mut grants = delegated.clone();
    grants.authority = granting();
    assert!(grants.is_well_formed());
    let names_its_parent = Scope {
        scope: parent,
        ..delegated
    };
    assert!(!names_its_parent.is_well_formed());
    grants.scope = parent;
    assert!(!grants.is_well_formed());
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
        schema_version: SchemaVersion::new(2).unwrap(),
        delivered_by: DeliveredBy::Unrecorded,
    };
    assert_eq!(event, expected);
    let correlation_id = CorrelationId::mint(at(5), 1).unwrap();
    event.subjects = vec![subject(1), subject(2)];
    event.task = Some(task_id());
    event.correlation_id = Some(correlation_id);
    event.delivered_by = DeliveredBy::Connection(ConnectionId::new("intake").unwrap());
    assert_eq!(event.subjects, [subject(1), subject(2)]);
    assert_eq!(event.task, Some(task_id()));
    assert_eq!(event.correlation_id, Some(correlation_id));
    assert_eq!(
        event.delivered_by,
        DeliveredBy::Connection(ConnectionId::new("intake").unwrap())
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
        exposed: false,
        read_private: false,
        woken: false,
        grants_since_step: 0,
        scope,
        compartment,
        created_at,
        schema_version: SchemaVersion::INITIAL,
    };
    assert_eq!(task, expected);
    assert!(task.is_well_formed());
    let parent_task = TaskId::mint(at(3), 2).unwrap();
    let lease_holder = WorkerId::mint(at(6), 1).unwrap();
    task.parent_task = Some(parent_task);
    task.lease_holder = Some(lease_holder);
    task.lease_expires_at = Some(at(30_100));
    assert_eq!(task.parent_task, Some(parent_task));
    assert_eq!(task.lease_holder, Some(lease_holder));
    assert_eq!(task.lease_expires_at, Some(at(30_100)));
    assert!(task.is_well_formed());
    let for_goal = Task::new(task_id(), Serves::Goal, scope, compartment, created_at);
    let for_goal_expected = Task {
        id: task_id(),
        parent_task: None,
        serves: Serves::Goal,
        lease_holder: None,
        fencing_token: FencingToken::INITIAL,
        state: TaskState::Pending,
        lease_expires_at: None,
        exposed: false,
        read_private: false,
        woken: false,
        grants_since_step: 0,
        scope,
        compartment,
        created_at,
        schema_version: SchemaVersion::INITIAL,
    };
    assert_eq!(for_goal, for_goal_expected);
}

#[test]
fn task_check_refuses_half_a_lease() {
    let (scope, compartment, created_at) = common();
    let holder = Some(WorkerId::mint(at(6), 1).unwrap());
    let expiry = Some(at(30_100));
    let leases = [
        (None, None, true),
        (holder, expiry, true),
        (holder, None, false),
        (None, expiry, false),
    ];
    for serves in [Serves::Goal, Serves::Finding(subject(3))] {
        for parent_task in [None, Some(TaskId::mint(at(3), 2).unwrap())] {
            for (lease_holder, lease_expires_at, well_formed) in leases {
                let task = Task {
                    parent_task,
                    lease_holder,
                    lease_expires_at,
                    ..Task::new(task_id(), serves, scope, compartment, created_at)
                };
                assert_eq!(
                    task.is_well_formed(),
                    well_formed,
                    "{serves:?}, parent {parent_task:?}, holder {lease_holder:?}, expiry {lease_expires_at:?}"
                );
                for state in [
                    TaskState::Running,
                    TaskState::Waiting,
                    TaskState::Done,
                    TaskState::Cancelled,
                ] {
                    let moved = Task {
                        state,
                        fencing_token: FencingToken::new(2).unwrap(),
                        ..task.clone()
                    };
                    assert_eq!(moved.is_well_formed(), well_formed, "{moved:?}");
                }
            }
        }
    }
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
        task_id(),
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
    operation.receipt = Some(Receipt::new("item-42").unwrap());
    assert_eq!(operation.receipt, Some(Receipt::new("item-42").unwrap()));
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
        schema_version: SchemaVersion::new(2).unwrap(),
        trace: None,
        cause: Cause::Unrecorded,
        inputs: Vec::new(),
        started_at: None,
        ended_at: None,
        component: None,
        outcome: None,
    };
    assert_eq!(entry, expected);
    let fetchable = PayloadRef::Fetchable {
        locator: Locator::new("https://example.test/trace/1").unwrap(),
        hash: ContentHash::of(b"trace"),
    };
    let fetched = TraceEntry::new(
        id,
        task_id(),
        run,
        expected.kind.clone(),
        fetchable.clone(),
        cost,
        scope,
        compartment,
        created_at,
    );
    assert_eq!(
        fetched,
        TraceEntry {
            payload_ref: fetchable,
            ..expected.clone()
        }
    );
    entry.model_version = Some(ModelVersion::new("model-7").unwrap());
    entry.instruction_version = Some(InstructionVersion::new("v3").unwrap());
    assert_eq!(
        entry.model_version,
        Some(ModelVersion::new("model-7").unwrap())
    );
    assert_eq!(
        entry.instruction_version,
        Some(InstructionVersion::new("v3").unwrap())
    );
    let first = TraceId::mint(at(7), 3).unwrap();
    let component = Component::new(
        ComponentName::new("kernel").unwrap(),
        ComponentVersion::new("0.1.0").unwrap(),
    );
    let failed = Outcome::failed(
        FaultClass::UnknownOutcome,
        FaultCode::new("lost-response").unwrap(),
    );
    entry.trace = Some(first);
    entry.cause = Cause::By(Key::TraceEntry(first));
    entry.inputs = vec![Key::Task(task_id()), Key::TraceEntry(first)];
    entry.started_at = Some(at(8));
    entry.ended_at = Some(at(9));
    entry.component = Some(component.clone());
    entry.outcome = Some(failed.clone());
    assert_eq!(entry.trace, Some(first));
    assert_eq!(entry.cause, Cause::By(Key::TraceEntry(first)));
    assert_eq!(entry.inputs, [Key::Task(task_id()), Key::TraceEntry(first)]);
    assert_eq!(
        (entry.started_at, entry.ended_at),
        (Some(at(8)), Some(at(9)))
    );
    assert_eq!(component.name().as_str(), "kernel");
    assert_eq!(component.version().as_str(), "0.1.0");
    assert_eq!(entry.component, Some(component));
    assert_eq!(
        failed,
        Outcome::Failed {
            class: FaultClass::UnknownOutcome,
            code: FaultCode::new("lost-response").unwrap(),
        }
    );
    assert_eq!(entry.outcome, Some(failed));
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
    record.aliases = vec![Alias::new("flaky-login-test").unwrap()];
    assert_eq!(record.aliases, [Alias::new("flaky-login-test").unwrap()]);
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
    let owned = Link::new(
        id,
        subject(5),
        subject(6),
        expected.kind.clone(),
        Origin::Owner,
        scope,
        compartment,
        created_at,
    );
    assert_eq!(
        owned,
        Link {
            origin: Origin::Owner,
            ..expected.clone()
        }
    );
    let evidence = vec![
        EvidenceRef::Event(EventId::mint(at(4), 2).unwrap()),
        EvidenceRef::Blob(ContentHash::of(b"log")),
    ];
    link.evidence = evidence.clone();
    link.checked_commit = Some(CommitId::new("4e9cb65").unwrap());
    assert_eq!(link.evidence, evidence);
    assert_eq!(link.checked_commit, Some(CommitId::new("4e9cb65").unwrap()));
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
    assert_eq!(
        trusted,
        Claim {
            untrusted_origin: false,
            ..expected.clone()
        }
    );
    let evidence = vec![EvidenceRef::Trace(TraceId::mint(at(7), 4).unwrap())];
    claim.evidence = evidence.clone();
    assert_eq!(claim.evidence, evidence);
}

#[test]
fn source_cursor_builds_empty_and_full() {
    let (scope, compartment, created_at) = common();
    let source = SourceId::new("ci").unwrap();
    let mut cursor = SourceCursor::new(source.clone(), 45_000, scope, compartment, created_at);
    let expected = SourceCursor {
        source,
        position: Position::START,
        checked_at: None,
        last_failure: None,
        stale_after_ms: 45_000,
        pending_after_ms: 60_000,
        pending_alert_at: None,
        scope,
        compartment,
        created_at,
        schema_version: SchemaVersion::INITIAL,
    };
    assert_eq!(cursor, expected);
    let last_failure = IntakeFailure::new(
        at(150),
        PortError::new(PortErrorKind::Unavailable, "timed out"),
    );
    let filled = SourceCursor {
        source: SourceId::new("ci").unwrap(),
        position: Position::START,
        checked_at: Some(at(140)),
        last_failure: Some(last_failure.clone()),
        stale_after_ms: 45_000,
        pending_after_ms: 60_000,
        pending_alert_at: None,
        scope,
        compartment,
        created_at,
        schema_version: SchemaVersion::INITIAL,
    };
    cursor.checked_at = Some(at(140));
    cursor.last_failure = Some(last_failure.clone());
    assert_eq!(cursor.checked_at, Some(at(140)));
    assert_eq!(cursor.last_failure, Some(last_failure));
    assert_ne!(cursor, expected);
    assert_eq!(cursor, filled);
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
    assert_eq!(note.subjects, [subject(8)]);
    assert_eq!(note.sources, sources);
    assert_ne!(note, expected);
    let filled = Note {
        id,
        subjects: vec![subject(8)],
        sources,
        body,
        scope,
        compartment,
        created_at,
        schema_version: SchemaVersion::INITIAL,
    };
    assert_eq!(note, filled);
}

#[test]
fn keys_order_by_kind_then_identity() {
    let (scope, compartment, _) = common();
    let operation = OperationId::derive(
        compartment,
        task_id(),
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
        Key::Spend(ScopeId::mint(late, u128::MAX).unwrap()),
        Key::Connection(ConnectionId::new("a").unwrap()),
    ];
    for (i, earlier) in in_kind_order.iter().enumerate() {
        for later in &in_kind_order[i + 1..] {
            assert!(earlier < later, "{earlier:?} < {later:?}");
            assert!(later > earlier, "{later:?} > {earlier:?}");
        }
    }
    let mut sorted: Vec<Key> = in_kind_order.iter().rev().cloned().collect();
    sorted.sort();
    assert_eq!(sorted, in_kind_order);
    assert!(Key::Scope(scope) < Key::Scope(ScopeId::mint(at(2), 0).unwrap()));
    let second_last = ScopeId::mint(at((1 << 48) - 2), u128::MAX).unwrap();
    let last = ScopeId::mint(late, 0).unwrap();
    assert!(Key::Scope(second_last) < Key::Scope(last));
    let other_operation = OperationId::derive(
        compartment,
        task_id(),
        Serves::Goal,
        &EffectKind::new("comment").unwrap(),
        &DestinationId::new("chat").unwrap(),
    );
    assert_ne!(operation, other_operation);
    assert_eq!(
        Key::Operation(operation).cmp(&Key::Operation(other_operation)),
        operation.cmp(&other_operation)
    );
    assert!(
        Key::SourceCursor(SourceId::new("a").unwrap())
            < Key::SourceCursor(SourceId::new("b").unwrap())
    );
}

#[test]
fn records_and_key_derive_debug_clone_and_eq() {
    fn derives<T: core::fmt::Debug + Clone + Eq>() {}
    derives::<Scope>();
    derives::<Event>();
    derives::<Task>();
    derives::<Wait>();
    derives::<Operation>();
    derives::<TraceEntry>();
    derives::<Subject>();
    derives::<Link>();
    derives::<Claim>();
    derives::<SourceCursor>();
    derives::<Note>();
    derives::<Connection>();
    derives::<Key>();
}

#[test]
fn connection_state_derives_as_its_sibling_states_do() {
    fn derives<T: core::fmt::Debug + Copy + Eq + core::hash::Hash>() {}
    derives::<ConnectionState>();
}

#[test]
fn spend_builds_empty_and_full() {
    let (scope, compartment, created_at) = common();
    let mut spend = Spend::new(scope, compartment, created_at);
    let expected = Spend {
        settled: Cost::from_billionths(0),
        holds: Vec::new(),
        scope,
        compartment,
        created_at,
        schema_version: SchemaVersion::new(3).unwrap(),
    };
    assert_eq!(spend, expected);
    let correlation = CorrelationId::mint(at(4), 1).unwrap();
    let hold = Hold::new(correlation, Cost::from_billionths(5), at(150));
    assert_eq!(
        (hold.correlation, hold.amount, hold.reserved_at),
        (correlation, Cost::from_billionths(5), at(150))
    );
    assert_eq!(hold.call, None);
    spend.settled = Cost::from_billionths(9);
    spend.holds = vec![hold.clone()];
    assert_eq!(spend.sum(), Some(Cost::from_billionths(14)));
    assert_eq!(spend.holds, [hold]);
}

#[test]
fn spend_key_sorts_after_note_and_derives() {
    fn derives<T: core::fmt::Debug + Clone + Eq>() {}
    derives::<Spend>();
    derives::<Hold>();
    let late = at((1 << 48) - 1);
    let note = Key::Note(NoteId::mint(late, u128::MAX).unwrap());
    let spend = Key::Spend(ScopeId::mint(at(0), 0).unwrap());
    assert!(note < spend, "{note:?} < {spend:?}");
    let scope = ScopeId::mint(at(1), 1).unwrap();
    let record = Spend::new(scope, CompartmentId::of(scope), at(2));
    assert_eq!(
        crate::ports::record_store::Record::Spend(record).key(),
        Key::Spend(scope)
    );
}
