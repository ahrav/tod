use super::{
    Alias, Authority, Budget, CancelRule, Claim, ClaimId, ClaimState, CommitId, CompartmentId,
    ContentHash, CorrelationId, Cost, DeliveryId, DeliveryKey, DestinationId, EffectKind, Event,
    EventId, EventKind, EventStatus, EvidenceRef, FencingToken, GoalVersion, InstructionVersion,
    IntakeFailure, Key, Link, LinkId, LinkKind, Locator, ModelVersion, Note, NoteId, Operation,
    OperationId, OperationState, Origin, PayloadRef, Position, Receipt, RunId, SchemaVersion,
    Scope, ScopeId, Serves, SourceCursor, SourceId, Statement, Subject, SubjectId, SubjectKind,
    Task, TaskId, TaskState, Timestamp, TraceEntry, TraceId, TraceKind, Trigger, Wait, WaitState,
    WorkerId,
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
        scope: id,
        compartment,
        created_at,
        schema_version: SchemaVersion::INITIAL,
    };
    assert_eq!(scope, expected);
    assert!(scope.is_well_formed());
    let bare = Scope::new(id, Authority::empty(), budget, compartment, created_at);
    assert_eq!(
        bare,
        Scope {
            authority: Authority::empty(),
            ..expected.clone()
        }
    );
    let parent = ScopeId::mint(at(0), 9).unwrap();
    scope.parent = Some(parent);
    assert_eq!(scope.parent, Some(parent));
    assert!(scope.is_well_formed());
}

#[test]
fn scope_check_refuses_a_scope_other_than_its_id() {
    let (other, compartment, created_at) = common();
    let id = ScopeId::mint(at(1), 7).unwrap();
    let parent = ScopeId::mint(at(0), 9).unwrap();
    let root = Scope::new(
        id,
        Authority::empty(),
        Budget::capped_at(Cost::from_billionths(5)),
        compartment,
        created_at,
    );
    assert_eq!(
        root,
        Scope {
            id,
            parent: None,
            goal_version: GoalVersion::INITIAL,
            authority: Authority::empty(),
            budget: Budget::capped_at(Cost::from_billionths(5)),
            scope: id,
            compartment,
            created_at,
            schema_version: SchemaVersion::INITIAL,
        }
    );
    let later = ScopeId::mint(at(2), 0).unwrap();
    let granting = Authority::empty()
        .with_read(CompartmentId::of(ScopeId::mint(at(1), 3).unwrap()))
        .with_publish(DestinationId::new("tracker").unwrap());
    let budgets = [
        Budget::capped_at(Cost::from_billionths(0)),
        Budget::capped_at(Cost::from_billionths(5)),
    ];
    for (authority, budget) in [Authority::empty(), granting]
        .into_iter()
        .flat_map(|authority| budgets.map(|budget| (authority.clone(), budget)))
    {
        let root = Scope {
            authority,
            budget,
            ..root.clone()
        };
        assert!(
            root.is_well_formed(),
            "a root under {:?} and {:?}",
            root.authority,
            root.budget
        );
        for wrong in [other, later, compartment.scope()] {
            assert_ne!(wrong, id);
            for parent in [None, Some(parent)] {
                let scope = Scope {
                    parent,
                    scope: wrong,
                    ..root.clone()
                };
                assert!(
                    !scope.is_well_formed(),
                    "scope {wrong:?} under {parent:?}, {:?} and {:?}",
                    scope.authority,
                    scope.budget
                );
            }
        }
        let delegated = Scope {
            parent: Some(parent),
            ..root.clone()
        };
        assert!(
            delegated.is_well_formed(),
            "a delegated scope under {:?} is well formed",
            delegated.authority
        );
        let names_its_parent = Scope {
            scope: parent,
            ..delegated
        };
        assert!(
            !names_its_parent.is_well_formed(),
            "a scope that names its parent is refused under {:?}",
            names_its_parent.authority
        );
    }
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
    assert_eq!(event.subjects, [subject(1), subject(2)]);
    assert_eq!(event.task, Some(task_id()));
    assert_eq!(event.correlation_id, Some(correlation_id));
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
    assert_eq!(
        Task::new(task_id(), Serves::Goal, scope, compartment, created_at),
        Task {
            serves: Serves::Goal,
            ..expected.clone()
        }
    );
    let parent_task = TaskId::mint(at(3), 2).unwrap();
    let lease_holder = WorkerId::mint(at(6), 1).unwrap();
    task.parent_task = Some(parent_task);
    task.lease_holder = Some(lease_holder);
    task.lease_expires_at = Some(at(30_100));
    assert_eq!(task.parent_task, Some(parent_task));
    assert_eq!(task.lease_holder, Some(lease_holder));
    assert_eq!(task.lease_expires_at, Some(at(30_100)));
    assert!(task.is_well_formed());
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
    let states = [
        TaskState::Pending,
        TaskState::Running,
        TaskState::Waiting,
        TaskState::Done,
        TaskState::Cancelled,
    ];
    // A state added to the record stops the build at this match; naming it in the list above is a manual step.
    for state in states {
        match state {
            TaskState::Pending
            | TaskState::Running
            | TaskState::Waiting
            | TaskState::Done
            | TaskState::Cancelled => {}
        }
    }
    let tokens = [FencingToken::INITIAL, FencingToken::new(7).unwrap()];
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
                for state in states {
                    for fencing_token in tokens {
                        let task = Task {
                            state,
                            fencing_token,
                            ..task.clone()
                        };
                        assert_eq!(
                            task.is_well_formed(),
                            well_formed,
                            "{serves:?}, parent {parent_task:?}, holder {lease_holder:?}, \
                             expiry {lease_expires_at:?}, {state:?}, {fencing_token:?}"
                        );
                    }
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
        schema_version: SchemaVersion::INITIAL,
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
    let last_failure = IntakeFailure::new(
        at(150),
        PortError::new(PortErrorKind::Unavailable, "timed out"),
    );
    cursor.checked_at = Some(at(140));
    cursor.last_failure = Some(last_failure.clone());
    assert_eq!(cursor.checked_at, Some(at(140)));
    assert_eq!(cursor.last_failure, Some(last_failure.clone()));
    assert_ne!(cursor, expected);
    let checked_only = SourceCursor {
        checked_at: Some(at(140)),
        ..expected.clone()
    };
    assert_ne!(checked_only, expected, "a cursor with checked_at alone set");
    let failed_only = SourceCursor {
        last_failure: Some(last_failure.clone()),
        ..expected.clone()
    };
    assert_ne!(
        failed_only, expected,
        "a cursor with last_failure alone set"
    );
    let checked_later = SourceCursor {
        checked_at: Some(at(141)),
        ..cursor.clone()
    };
    assert_ne!(
        checked_later, cursor,
        "two full cursors that differ in checked_at alone"
    );
    let failed_otherwise = SourceCursor {
        last_failure: Some(IntakeFailure::new(
            at(150),
            PortError::new(PortErrorKind::Unavailable, "timed out again"),
        )),
        ..cursor.clone()
    };
    assert_ne!(
        failed_otherwise, cursor,
        "two full cursors that differ in last_failure alone"
    );
    assert_eq!(
        cursor,
        SourceCursor {
            checked_at: Some(at(140)),
            last_failure: Some(last_failure),
            ..expected.clone()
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
    assert_eq!(note.subjects, [subject(8)]);
    assert_eq!(note.sources, sources);
    assert_ne!(note, expected);
    let subjects_only = Note {
        subjects: vec![subject(8)],
        ..expected.clone()
    };
    assert_ne!(subjects_only, expected, "a note with subjects alone set");
    let sources_only = Note {
        sources: sources.clone(),
        ..expected.clone()
    };
    assert_ne!(sources_only, expected, "a note with sources alone set");
    let other_subject = Note {
        subjects: vec![subject(9)],
        ..note.clone()
    };
    assert_ne!(
        other_subject, note,
        "two full notes that differ in a subject alone"
    );
    let reordered = Note {
        sources: sources.iter().rev().cloned().collect(),
        ..note.clone()
    };
    assert_ne!(
        reordered, note,
        "two full notes that differ in the order of sources alone"
    );
    assert_eq!(
        note,
        Note {
            subjects: vec![subject(8)],
            sources,
            ..expected.clone()
        }
    );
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
    derives::<Key>();
}
