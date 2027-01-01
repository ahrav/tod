use super::{Alert, AlertKind};
use crate::records::{
    AliasSet, Authority, Budget, CompartmentId, ContentHash, Cost, EventId, FencingToken,
    GoalVersion, Key, NoteId, OperationId, SchemaVersion, Scope, ScopeId, ScopeState, SourceId,
    TaskId, Timestamp,
};

const ONSET: u64 = 1_700_000_060_000;
const PAUSED: u64 = 1_700_000_000_000;
const LAST_MILLI: u64 = (1 << 48) - 1;

fn hex(id: NoteId) -> String {
    id.to_bytes()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn at(millis: u64) -> Timestamp {
    Timestamp::from_millis(millis)
}

fn source(name: &str) -> SourceId {
    SourceId::new(name).unwrap()
}

fn stale(name: &str, onset: u64) -> Alert {
    Alert::StaleIntake {
        source: source(name),
        onset: at(onset),
    }
}

fn old(name: &str, onset: u64) -> Alert {
    Alert::OldWork {
        source: source(name),
        onset: at(onset),
    }
}

fn pause(scope: ScopeId, onset: u64, expected: u64) -> Alert {
    Alert::Pause {
        scope,
        onset: at(onset),
        expected,
    }
}

fn restart(task: TaskId, onset: u64, token: u64) -> Alert {
    Alert::RestartBound {
        task,
        onset: at(onset),
        token: FencingToken::new(token).unwrap(),
    }
}

fn id(alert: &Alert) -> NoteId {
    alert.id().expect("an onset inside the id range")
}

#[test]
fn each_kind_has_its_known_answer_id() {
    assert_eq!(
        hex(id(&stale("ci", ONSET))),
        "018bcfe65260503aa2101e6a6470a7e8"
    );
    assert_eq!(
        hex(id(&old("ci", ONSET))),
        "018bcfe65260b4f6f2953323da6ca292"
    );
    assert_eq!(
        hex(id(&pause(ScopeId::STORE, PAUSED, 0))),
        "018bcfe568004a8fd8d2f1031035e339"
    );
}

#[test]
fn the_onset_is_the_id_s_time() {
    let later = at(ONSET + 1);
    let pairs = [
        (stale("ci", ONSET), stale("ci", ONSET + 1)),
        (old("ci", ONSET), old("ci", ONSET + 1)),
        (
            pause(ScopeId::STORE, ONSET, 4),
            pause(ScopeId::STORE, ONSET + 1, 4),
        ),
    ];
    for (first, second) in pairs {
        assert_eq!(second.onset(), later);
        let (one, other) = (id(&first).to_bytes(), id(&second).to_bytes());
        assert_ne!(one, other, "{first:?}");
        assert_eq!(one[6..], other[6..], "{first:?} keeps its draw");
        let time = NoteId::mint(at(ONSET), 0).unwrap().to_bytes();
        assert_eq!(time[..6], one[..6], "{first:?} carries its onset");
        let next = NoteId::mint(later, 0).unwrap().to_bytes();
        assert_eq!(
            next[..6],
            other[..6],
            "{second:?} carries its onset to the millisecond"
        );
    }
}

#[test]
fn each_input_changed_alone_changes_the_id() {
    let other_scope = ScopeId::mint(at(5), 9).unwrap();
    let stale_id = id(&stale("ci", ONSET));
    let old_id = id(&old("ci", ONSET));
    let pause_id = id(&pause(ScopeId::STORE, ONSET, 0));
    assert_ne!(stale_id, old_id, "the kind");
    assert_ne!(stale_id, pause_id);
    assert_ne!(old_id, pause_id);
    let high = 256;
    let changed = [
        (stale_id, id(&stale("cj", ONSET))),
        (stale_id, id(&stale("ci2", ONSET))),
        (old_id, id(&old("cj", ONSET))),
        (pause_id, id(&pause(ScopeId::STORE, ONSET, 1))),
        (pause_id, id(&pause(other_scope, ONSET, 0))),
        (
            id(&pause(ScopeId::STORE, ONSET, 1)),
            id(&pause(ScopeId::STORE, ONSET, high)),
        ),
        (pause_id, id(&pause(ScopeId::STORE, ONSET, high))),
    ];
    for (one, other) in changed {
        assert_ne!(one, other);
    }
    assert_eq!(
        id(&stale("ci", ONSET)),
        stale_id,
        "the id is a function of its inputs"
    );
}

#[test]
fn no_id_past_the_id_range() {
    let scope = ScopeId::mint(at(1), 1).unwrap();
    for millis in [LAST_MILLI + 1, u64::MAX] {
        assert_eq!(stale("ci", millis).id(), None);
        assert_eq!(old("ci", millis).id(), None);
        assert_eq!(pause(ScopeId::STORE, millis, 0).id(), None);
        assert_eq!(
            restart(TaskId::from_bytes([0x5a; 16]), millis, 8).id(),
            None
        );
        let note = stale("ci", millis).note(scope, CompartmentId::of(scope), at(1));
        assert_eq!(note, None);
    }
    let last = NoteId::mint(at(LAST_MILLI), 0).unwrap().to_bytes();
    let alerts = [
        stale("ci", LAST_MILLI),
        old("ci", LAST_MILLI),
        pause(ScopeId::STORE, LAST_MILLI, 0),
        restart(TaskId::from_bytes([0x5a; 16]), LAST_MILLI, 8),
    ];
    for alert in alerts {
        let id = alert.id();
        let id = id.unwrap_or_else(|| panic!("{alert:?}: the last millisecond has an id"));
        assert_eq!(id.to_bytes()[..6], last[..6], "{alert:?} carries its onset");
        let note = alert.note(scope, CompartmentId::of(scope), at(1));
        assert_eq!(note.map(|note| note.id), Some(id), "{alert:?}: its note");
    }
}

#[test]
fn the_four_kinds_keep_their_codes_and_texts() {
    let kinds = [
        (AlertKind::StaleIntake, 1, "tod alert v1: stale intake"),
        (AlertKind::OldWork, 2, "tod alert v1: old work"),
        (AlertKind::Pause, 3, "tod alert v1: pause"),
        (AlertKind::Budget, 4, "tod alert v1: budget"),
        (AlertKind::RestartBound, 5, "tod alert v1: restart bound"),
    ];
    let budget = Alert::Budget {
        scope: ScopeId::mint(at(1), 1).unwrap(),
        onset: at(ONSET),
        version: 1,
    };
    let alerts = [
        stale("ci", ONSET),
        old("ci", ONSET),
        pause(ScopeId::STORE, ONSET, 0),
        budget,
        restart(TaskId::mint(at(1), 1).unwrap(), ONSET, 8),
    ];
    for ((kind, code, text), alert) in kinds.into_iter().zip(alerts) {
        assert_eq!((kind.code(), kind.text()), (code, text));
        assert_eq!((alert.kind(), alert.text()), (kind, text));
        assert_eq!(alert.onset(), at(ONSET));
    }
}

#[test]
fn an_alert_s_note_cites_its_subject_alone() {
    let scope = ScopeId::mint(at(1), 1).unwrap();
    let compartment = CompartmentId::of(ScopeId::mint(at(1), 2).unwrap());
    let cases = [
        (stale("ci", ONSET), Key::SourceCursor(source("ci"))),
        (old("ci", ONSET), Key::SourceCursor(source("ci"))),
        (pause(ScopeId::STORE, ONSET, 0), Key::Scope(ScopeId::STORE)),
        (
            restart(TaskId::from_bytes([0x5a; 16]), ONSET, 8),
            Key::Task(TaskId::from_bytes([0x5a; 16])),
        ),
    ];
    for (alert, subject) in cases {
        assert_eq!(alert.subject(), subject);
        let note = alert.note(scope, compartment, at(7)).unwrap();
        assert_eq!(note.id, id(&alert));
        assert_eq!(note.body, ContentHash::of(alert.text().as_bytes()));
        assert_eq!(note.sources, vec![subject]);
        assert!(note.subjects.is_empty());
        assert_eq!(
            (note.scope, note.compartment, note.created_at),
            (scope, compartment, at(7))
        );
    }
}

#[test]
fn the_store_s_scope_is_the_last_id_and_holds_nothing() {
    assert_eq!(ScopeId::STORE.to_bytes(), [0xff; 16]);
    let created = at(42);
    let store = Scope::store(created);
    let zero = Budget::capped_at(Cost::from_billionths(0));
    let compartment = CompartmentId::of(ScopeId::STORE);
    assert_eq!(store.id, ScopeId::STORE);
    assert_eq!(store.goal_version, GoalVersion::INITIAL);
    assert_eq!(store.schema_version, SchemaVersion::INITIAL);
    assert_eq!(store.parent, None);
    assert_eq!(store.paused_at, None);
    assert_eq!(store.authority, Authority::empty());
    assert_eq!(store.budget, zero);
    assert_eq!(store.name.as_str(), "ffffffffffffffffffffffffffffffff");
    assert_eq!(store.aliases, AliasSet::empty());
    assert_eq!(store.purpose, None);
    assert_eq!(store.state, ScopeState::Active);
    assert_eq!(
        (store.scope, store.compartment),
        (ScopeId::STORE, compartment)
    );
    assert_eq!(store.created_at, created);
    assert!(store.is_well_formed());
    for millis in [0, 1, LAST_MILLI] {
        let minted = ScopeId::mint(at(millis), u128::MAX).unwrap();
        assert!(minted <= ScopeId::STORE);
    }
}

/// The low 80 bits of the draw that `frame`, written byte by byte, hashes to: bytes 6 to 15 of the digest.
fn draw_of(frame: &[u8]) -> [u8; 10] {
    let digest = blake3::hash(frame);
    let mut tail = [0; 10];
    tail.copy_from_slice(&digest.as_bytes()[6..16]);
    tail
}

/// The digest's input, written from literal bytes: a pause's expected version in little-endian order, and a
/// cursor subject of 257 bytes, whose length takes a second byte in its prefix.
#[test]
fn the_frame_is_the_written_bytes() {
    let expected: u64 = 0x0102_0304_0506_0708;
    let mut frame = vec![0x01];
    frame.extend_from_slice(&[1, 0, 0, 0, 0, 0, 0, 0, 0x03]);
    frame.extend_from_slice(&[17, 0, 0, 0, 0, 0, 0, 0, 0x01]);
    frame.extend_from_slice(&[0xff; 16]);
    frame.extend_from_slice(&[8, 0, 0, 0, 0, 0, 0, 0]);
    frame.extend_from_slice(&[0x08, 0x07, 0x06, 0x05, 0x04, 0x03, 0x02, 0x01]);
    let paused = id(&pause(ScopeId::STORE, PAUSED, expected));
    assert_eq!(paused.to_bytes()[6..], draw_of(&frame), "a pause's frame");
    frame[9] = 0x04;
    let refused = Alert::Budget {
        scope: ScopeId::STORE,
        onset: at(PAUSED),
        version: expected,
    };
    assert_eq!(
        id(&refused).to_bytes()[6..],
        draw_of(&frame),
        "a budget alert's frame"
    );

    let name = "s".repeat(256);
    let mut frame = vec![0x01];
    frame.extend_from_slice(&[1, 0, 0, 0, 0, 0, 0, 0, 0x01]);
    frame.extend_from_slice(&[0x01, 0x01, 0, 0, 0, 0, 0, 0, 0x0a]);
    frame.extend_from_slice(name.as_bytes());
    let long = id(&stale(&name, ONSET));
    assert_eq!(
        long.to_bytes()[6..],
        draw_of(&frame),
        "a long source's frame"
    );
}

/// The restart alert's frame: the version byte, the code, the task's key and the token in little-endian order.
/// A later stand of the task, at a higher token, takes another id.
#[test]
fn a_restart_alert_s_frame_is_the_written_bytes() {
    let task = TaskId::from_bytes([0x5a; 16]);
    let token: u64 = 0x0102_0304_0506_0708;
    let alert = restart(task, PAUSED, token);
    let mut frame = vec![0x01];
    frame.extend_from_slice(&[1, 0, 0, 0, 0, 0, 0, 0, 0x05]);
    frame.extend_from_slice(&[17, 0, 0, 0, 0, 0, 0, 0, 0x03]);
    frame.extend_from_slice(&[0x5a; 16]);
    frame.extend_from_slice(&[8, 0, 0, 0, 0, 0, 0, 0]);
    frame.extend_from_slice(&[0x08, 0x07, 0x06, 0x05, 0x04, 0x03, 0x02, 0x01]);
    let bytes = id(&alert).to_bytes();
    assert_eq!(bytes[6..], draw_of(&frame), "a restart alert's frame");
    let time = NoteId::mint(at(PAUSED), 0).unwrap().to_bytes();
    assert_eq!(bytes[..6], time[..6], "the id carries the onset");
    let later = id(&restart(task, PAUSED, token + 1));
    assert_ne!(later, id(&alert), "a later stand takes another id");
    let other = id(&restart(TaskId::from_bytes([0x5b; 16]), PAUSED, token));
    assert_ne!(other, id(&alert), "another task takes another id");
}

fn unheld(task: u8, onset: u64, operation: u8) -> Alert {
    Alert::OperationUnheld {
        task: TaskId::from_bytes([task; 16]),
        onset: at(onset),
        operation: OperationId::from_bytes([operation; 32]),
    }
}

#[test]
fn an_unheld_operation_s_alert_keeps_its_code_its_text_its_id_and_its_note() {
    let (alert, text) = (unheld(0x5a, ONSET, 0xa5), "tod alert v1: operation unheld");
    let kind = AlertKind::OperationUnheld;
    assert_eq!((kind.code(), kind.text()), (6, text));
    assert_eq!((alert.kind(), alert.text()), (kind, text));
    assert_eq!(alert.onset(), at(ONSET));
    assert_eq!(hex(id(&alert)), "018bcfe65260c9b642de62dfa02a5722");
    for other in [unheld(0x5b, ONSET, 0xa5), unheld(0x5a, ONSET, 0xa6)] {
        assert_ne!(id(&other), id(&alert), "{other:?}");
    }
    assert_eq!(unheld(0x5a, LAST_MILLI + 1, 0xa5).id(), None);
    let scope = ScopeId::mint(at(1), 1).unwrap();
    let compartment = CompartmentId::of(ScopeId::mint(at(1), 2).unwrap());
    let note = alert.note(scope, compartment, at(7)).unwrap();
    assert_eq!(note.id, id(&alert));
    assert_eq!(note.body, ContentHash::of(text.as_bytes()));
    assert_eq!(note.sources, [Key::Task(TaskId::from_bytes([0x5a; 16]))]);
    assert!(note.subjects.is_empty());
    assert_eq!(
        (note.scope, note.compartment, note.created_at),
        (scope, compartment, at(7))
    );
}

#[test]
fn an_unheld_operation_s_frame_is_the_written_bytes() {
    let mut frame = vec![0x01];
    frame.extend_from_slice(&[1, 0, 0, 0, 0, 0, 0, 0, 0x06]);
    frame.extend_from_slice(&[17, 0, 0, 0, 0, 0, 0, 0, 0x03]);
    frame.extend_from_slice(&[0x5a; 16]);
    frame.extend_from_slice(&[32, 0, 0, 0, 0, 0, 0, 0]);
    frame.extend_from_slice(&[0xa5; 32]);
    let bytes = id(&unheld(0x5a, ONSET, 0xa5)).to_bytes();
    assert_eq!(bytes[6..], draw_of(&frame));
}

#[test]
fn an_unheld_event_s_alert_has_its_kind_s_text_and_an_id_of_its_own() {
    let unheld_event = |task: u8, onset: u64, event: u8| Alert::EventUnheld {
        task: TaskId::from_bytes([task; 16]),
        onset: at(onset),
        event: EventId::from_bytes([event; 16]),
    };
    let (alert, operation) = (unheld_event(0x5a, ONSET, 0xa5), unheld(0x5a, ONSET, 0xa5));
    let facts = |alert: &Alert| (alert.kind(), alert.text(), alert.subject(), alert.onset());
    assert_eq!(facts(&alert), facts(&operation));
    assert_eq!(hex(id(&alert)), "018bcfe65260a116f60e60360d0915d2");
    let others = [
        operation,
        unheld_event(0x5b, ONSET, 0xa5),
        unheld_event(0x5a, ONSET, 0xa6),
    ];
    for other in others {
        assert_ne!(id(&other), id(&alert), "{other:?}");
    }
    assert_eq!(unheld_event(0x5a, LAST_MILLI + 1, 0xa5).id(), None);
    let mut frame = vec![0x01];
    frame.extend_from_slice(&[1, 0, 0, 0, 0, 0, 0, 0, 0x06]);
    frame.extend_from_slice(&[17, 0, 0, 0, 0, 0, 0, 0, 0x03]);
    frame.extend_from_slice(&[0x5a; 16]);
    frame.extend_from_slice(&[16, 0, 0, 0, 0, 0, 0, 0]);
    frame.extend_from_slice(&[0xa5; 16]);
    assert_eq!(id(&alert).to_bytes()[6..], draw_of(&frame));
}
