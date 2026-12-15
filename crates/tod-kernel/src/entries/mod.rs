//! `bind` commits a task's first trace entry with the task. The commit that stores an operation's outcome
//! includes the receipt or error entry. If the commit settles an attempt left open, it also includes that
//! attempt's entry. An entry's id derives from its role, its task's id and its operation's id. A verb computes
//! the key of the task's first entry from the operation's `task` field, and the outcome's entries cite that key.
//!
//! `docs/decisions/205-the-ids-the-run-and-the-payload-of-an-entry-a-verb-writes.md` specifies the id framing
//! and its known answers. `docs/decisions/205-each-error-a-verb-records-on-an-operation-has-a-class-and-a.md`
//! specifies the table of recorded errors.

use tod_core::ports::record_store::{Expect, Record, Transaction};
use tod_core::records::{
    Cause, CompartmentId, ContentHash, ContentHasher, Cost, EventId, FaultClass, FaultCode, Key,
    OperationId, Outcome, PayloadRef, RunId, ScopeId, TaskId, Timestamp, TraceEntry, TraceId,
    TraceKind,
};

/// The version byte that opens the digest input of every id this module derives. A stored entry's key follows
/// from this byte, the role texts and the framing of [`derive`], so a build that changes one of them derives
/// other keys for the same task and operation.
const ENCODING: u8 = 1;

/// The role text of a task's host run, the `run` of every entry the verbs write for that task.
const HOST_RUN: &str = "host-run";

/// The kind label of a task's first entry.
const BIND: &str = "bind";
/// The kind label of a receipt's entry.
const RECEIPT: &str = "receipt";
/// The kind label of an entry about a send of an operation, from its mark on.
const SEND: &str = "send";

/// Verbs store at most one entry per role for each pair of a task and an operation. A role's text is an input
/// of the entry's id.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Role {
    /// A task's first entry.
    First,
    /// An operation that entered `Confirmed` with a receipt.
    Receipt,
    /// An operation that entered `Unknown`.
    Unknown,
    /// An operation that entered `Failed`.
    Failed,
    /// An attempt left open.
    LeftOpen,
}

impl Role {
    #[deny(
        clippy::wildcard_enum_match_arm,
        clippy::match_wildcard_for_single_variants
    )]
    const fn text(self) -> &'static str {
        match self {
            Self::First => "first",
            Self::Receipt => "receipt",
            Self::Unknown => "unknown",
            Self::Failed => "failed",
            Self::LeftOpen => "left-open",
        }
    }

    #[deny(
        clippy::wildcard_enum_match_arm,
        clippy::match_wildcard_for_single_variants
    )]
    const fn label(self) -> &'static str {
        match self {
            Self::First => BIND,
            Self::Receipt => RECEIPT,
            Self::Unknown | Self::Failed | Self::LeftOpen => SEND,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Recorded {
    /// A first send's refusal while the call's own mark holds the version read; the commit stores `Failed`.
    Refused,
    /// A refusal where the call skipped the first mark or the operation's version advanced after that mark; the
    /// commit stores `Unknown`.
    RefusedNotFinal,
    /// The commit stores `Unknown` for an inconclusive destination answer.
    NoValidAnswer,
    LeftOpen,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Reply {
    Receipt { left_open: bool },
    Refused,
    RefusedNotFinal,
    NoValidAnswer { left_open: bool },
}

#[deny(
    clippy::wildcard_enum_match_arm,
    clippy::match_wildcard_for_single_variants
)]
const fn row(error: Recorded) -> (FaultClass, &'static str, Role) {
    match error {
        Recorded::Refused => (
            FaultClass::InvalidInput,
            "destination-refused",
            Role::Failed,
        ),
        Recorded::RefusedNotFinal => (
            FaultClass::UnknownOutcome,
            "destination-refused-not-final",
            Role::Unknown,
        ),
        Recorded::NoValidAnswer => (
            FaultClass::UnknownOutcome,
            "destination-no-valid-answer",
            Role::Unknown,
        ),
        Recorded::LeftOpen => (
            FaultClass::UnknownOutcome,
            "mark-without-outcome",
            Role::LeftOpen,
        ),
    }
}

/// # Panics
///
/// `failed` panics if `FaultCode::new` rejects the code of `error`'s row.
fn failed(error: Recorded) -> Outcome {
    let (class, code, _) = row(error);
    let code = FaultCode::new(code).expect("each code of the table is a valid code label");
    Outcome::failed(class, code)
}

/// # Panics
///
/// `kind` panics if `TraceKind::new` rejects `label`.
fn kind(label: &'static str) -> TraceKind {
    TraceKind::new(label).expect("each kind label of the verbs' entries is a valid kind label")
}

/// `derive` reads `task`'s first six bytes as a big-endian millisecond timestamp and the digest's first 16 bytes
/// as a big-endian `u128`. `ContentHasher` hashes the [`ENCODING`] byte, then three fields, each as its length
/// in 8 little-endian bytes and its bytes: `role.as_bytes()`, `task.to_bytes()` and `operation`.
///
/// # Panics
///
/// `derive` panics if `mint` returns `None`. The six-byte timestamp fits in 48 bits.
fn derive<T>(
    mint: fn(Timestamp, u128) -> Option<T>,
    role: &str,
    task: TaskId,
    operation: &[u8],
) -> T {
    let task = task.to_bytes();
    let mut hasher = ContentHasher::default();
    hasher.update(&[ENCODING]);
    for field in [role.as_bytes(), &task, operation] {
        hasher.update(&(field.len() as u64).to_le_bytes());
        hasher.update(field);
    }
    let mut head = [0; 16];
    head.copy_from_slice(&hasher.finish().as_bytes()[..16]);
    let mut millis = [0; 8];
    millis[2..].copy_from_slice(&task[..6]);
    let at = Timestamp::from_millis(u64::from_be_bytes(millis));
    mint(at, u128::from_be_bytes(head)).expect("a task id's time part lies inside the id range")
}

/// The third hash field contains the operation id's bytes for `Some(id)` and has length zero for `None`, as
/// used by `put_first`.
fn entry_id(role: Role, task: TaskId, operation: Option<OperationId>) -> TraceId {
    let operation = operation.as_ref().map_or(&[][..], |id| &id.as_bytes()[..]);
    derive(TraceId::mint, role.text(), task, operation)
}

fn host_run(task: TaskId) -> RunId {
    derive(RunId::mint, HOST_RUN, task, &[])
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Place {
    pub(crate) task: TaskId,
    pub(crate) scope: ScopeId,
    pub(crate) compartment: CompartmentId,
}

fn put(
    transaction: Transaction,
    role: Role,
    place: Place,
    operation: Option<OperationId>,
    cause: Key,
    outcome: Outcome,
    at: Timestamp,
) -> Transaction {
    let Place {
        task,
        scope,
        compartment,
    } = place;
    let id = entry_id(role, task, operation);
    let payload = PayloadRef::Stored(ContentHash::of(&[]));
    let cost = Cost::from_billionths(0);
    let run = host_run(task);
    let label = kind(role.label());
    let mut entry = TraceEntry::new(id, task, run, label, payload, cost, scope, compartment, at);
    entry.cause = Cause::By(cause);
    entry.inputs = operation.map(Key::Operation).into_iter().collect();
    entry.outcome = Some(outcome);
    transaction.put(Record::TraceEntry(entry), Expect::Absent)
}

pub(crate) fn put_first(
    transaction: Transaction,
    place: Place,
    event: EventId,
    at: Timestamp,
) -> Transaction {
    let (cause, completed) = (Key::Event(event), Outcome::Completed);
    put(transaction, Role::First, place, None, cause, completed, at)
}

#[deny(
    clippy::wildcard_enum_match_arm,
    clippy::match_wildcard_for_single_variants
)]
pub(crate) fn put_outcome(
    transaction: Transaction,
    operation: OperationId,
    place: Place,
    reply: Reply,
    at: Timestamp,
) -> Transaction {
    let cause = Key::TraceEntry(entry_id(Role::First, place.task, None));
    let entry = |transaction, role, outcome| {
        let cause = cause.clone();
        put(
            transaction,
            role,
            place,
            Some(operation),
            cause,
            outcome,
            at,
        )
    };
    let send = |transaction, error| entry(transaction, row(error).2, failed(error));
    let (left_open, error) = match reply {
        Reply::Receipt { left_open } => (left_open, None),
        Reply::Refused => (false, Some(Recorded::Refused)),
        Reply::RefusedNotFinal => (true, Some(Recorded::RefusedNotFinal)),
        Reply::NoValidAnswer { left_open } => (left_open, Some(Recorded::NoValidAnswer)),
    };
    let transaction = if left_open {
        send(transaction, Recorded::LeftOpen)
    } else {
        transaction
    };
    match error {
        None => entry(transaction, Role::Receipt, Outcome::Completed),
        Some(error) => send(transaction, error),
    }
}

#[cfg(test)]
mod tests {
    use tod_core::ports::record_store::{Record, Transaction};
    use tod_core::records::{
        Cause, CompartmentId, ContentHash, DestinationId, EffectKind, EventId, FaultClass,
        FaultCode, Key, OperationId, Outcome, ScopeId, Serves, TaskId, Timestamp,
    };

    use super::{
        Place, Recorded, Reply, Role, entry_id, failed, host_run, kind, put_first, put_outcome, row,
    };

    const TABLE: [(Recorded, FaultClass, &str, Role); 4] = [
        (
            Recorded::Refused,
            FaultClass::InvalidInput,
            "destination-refused",
            Role::Failed,
        ),
        (
            Recorded::RefusedNotFinal,
            FaultClass::UnknownOutcome,
            "destination-refused-not-final",
            Role::Unknown,
        ),
        (
            Recorded::NoValidAnswer,
            FaultClass::UnknownOutcome,
            "destination-no-valid-answer",
            Role::Unknown,
        ),
        (
            Recorded::LeftOpen,
            FaultClass::UnknownOutcome,
            "mark-without-outcome",
            Role::LeftOpen,
        ),
    ];

    /// Each arm of `place` evaluates `slot` in a const block, so an arm whose row is past the end of `TABLE` or
    /// names another variant fails the build.
    const fn slot(error: Recorded, at: usize) -> usize {
        assert!(TABLE[at].0 as u8 == error as u8, "a variant's own row");
        at
    }

    /// Each new `Recorded` variant requires an explicit arm in `place`.
    #[deny(
        clippy::wildcard_enum_match_arm,
        clippy::match_wildcard_for_single_variants
    )]
    const fn place(error: Recorded) -> usize {
        match error {
            Recorded::Refused => const { slot(Recorded::Refused, 0) },
            Recorded::RefusedNotFinal => const { slot(Recorded::RefusedNotFinal, 1) },
            Recorded::NoValidAnswer => const { slot(Recorded::NoValidAnswer, 2) },
            Recorded::LeftOpen => const { slot(Recorded::LeftOpen, 3) },
        }
    }

    #[test]
    fn each_recorded_error_has_one_row_and_a_code_of_its_own() {
        for (at, (error, class, code, role)) in TABLE.into_iter().enumerate() {
            assert_eq!(place(error), at, "{error:?} stands in its own row");
            assert_eq!(row(error), (class, code, role), "{error:?}");
            let code = FaultCode::new(code).expect("a code of the table is a code label");
            assert_eq!(failed(error), Outcome::failed(class, code), "{error:?}");
            for (other, ..) in &TABLE[at + 1..] {
                assert_ne!(row(error).1, row(*other).1, "{error:?} and {other:?}");
            }
        }
        let unknown = TABLE
            .iter()
            .filter(|row| row.1 == FaultClass::UnknownOutcome);
        let unknown: Vec<Recorded> = unknown.map(|row| row.0).collect();
        let three = [
            Recorded::RefusedNotFinal,
            Recorded::NoValidAnswer,
            Recorded::LeftOpen,
        ];
        assert_eq!(unknown, three, "three rows hold an unknown outcome");
        let labels = [
            (Role::First, "bind"),
            (Role::Receipt, "receipt"),
            (Role::Unknown, "send"),
            (Role::Failed, "send"),
            (Role::LeftOpen, "send"),
        ];
        for (role, label) in labels {
            assert_eq!(
                kind(role.label()).as_str(),
                label,
                "the kind label of {role:?}"
            );
        }
    }

    #[test]
    fn the_derived_ids_keep_their_known_answers() {
        let at = Timestamp::from_millis(1_800_000_000_000);
        let task = TaskId::mint(at, 0x7a5c).expect("a task id inside the range");
        let scope = ScopeId::mint(at, 0x5c0e).expect("a scope id inside the range");
        let kind = EffectKind::new("comment").expect("an effect kind");
        let to = DestinationId::new("tracker").expect("a destination");
        let compartment = CompartmentId::of(scope);
        let operation = OperationId::derive(compartment, task, Serves::Goal, &kind, &to);
        let first = entry_id(Role::First, task, None);
        let derived = [Role::Receipt, Role::Unknown, Role::Failed, Role::LeftOpen];
        let derived = derived.map(|role| entry_id(role, task, Some(operation)).to_string());
        let got = (first.to_string(), derived, host_run(task).to_string());
        let want = (
            String::from("01a3185c500093a93fd61d6bdaf3a12b"),
            [
                "01a3185c50000cc0fd5f46dc2cb18499",
                "01a3185c50005ecdcc38cafd5450e997",
                "01a3185c5000851cc8f19fa0f07c06d4",
                "01a3185c50009a516a56db7a2232ae86",
            ]
            .map(String::from),
            String::from("01a3185c50000bfcf2aae1b8b866141e"),
        );
        assert_eq!(got, want, "the ids of {task} and {operation:?}");

        let frame: [u8; 46] = [
            0x01, 0x05, 0, 0, 0, 0, 0, 0, 0, b'f', b'i', b'r', b's', b't', 0x10, 0, 0, 0, 0, 0, 0,
            0, 0x01, 0xa3, 0x18, 0x5c, 0x50, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0x7a, 0x5c, 0, 0, 0, 0, 0,
            0, 0, 0,
        ];
        let digest = ContentHash::of(&frame);
        let ids = (&first.to_bytes()[..6], &first.to_bytes()[6..]);
        let documented = (&task.to_bytes()[..6], &digest.as_bytes()[6..16]);
        assert_eq!(
            ids, documented,
            "the first role's 46 documented input bytes"
        );

        let place = Place {
            task,
            scope,
            compartment,
        };
        let event = EventId::mint(at, 0xe7).expect("an event id inside the range");
        let mut puts = vec![put_first(Transaction::new(), place, event, at)];
        let replies = [
            Reply::Receipt { left_open: false },
            Reply::Receipt { left_open: true },
            Reply::Refused,
            Reply::RefusedNotFinal,
            Reply::NoValidAnswer { left_open: false },
            Reply::NoValidAnswer { left_open: true },
        ];
        let outcome = |reply| put_outcome(Transaction::new(), operation, place, reply, at);
        puts.extend(replies.map(outcome));
        let mut stored: Vec<(String, String, String)> = Vec::new();
        for put in puts.iter().flat_map(Transaction::puts) {
            let Record::TraceEntry(entry) = put.record() else {
                panic!("a writer put {:?}", put.record());
            };
            let fact = match &entry.outcome {
                Some(Outcome::Failed { code, .. }) => String::from(code.as_str()),
                _ => String::from(entry.kind.as_str()),
            };
            let held = (fact, entry.id.to_string(), entry.run.to_string());
            if !stored.contains(&held) {
                stored.push(held);
            }
            if entry.kind.as_str() != "bind" {
                let cause = Cause::By(Key::TraceEntry(first));
                assert_eq!(entry.cause, cause, "{entry:?} cites the first entry");
            }
        }
        stored.sort();
        let run = "01a3185c50000bfcf2aae1b8b866141e";
        let mut want: Vec<(String, String, String)> = [
            ("bind", "01a3185c500093a93fd61d6bdaf3a12b"),
            ("receipt", "01a3185c50000cc0fd5f46dc2cb18499"),
            ("destination-refused", "01a3185c5000851cc8f19fa0f07c06d4"),
            (
                "destination-refused-not-final",
                "01a3185c50005ecdcc38cafd5450e997",
            ),
            (
                "destination-no-valid-answer",
                "01a3185c50005ecdcc38cafd5450e997",
            ),
            ("mark-without-outcome", "01a3185c50009a516a56db7a2232ae86"),
        ]
        .map(|(fact, id)| (String::from(fact), String::from(id), String::from(run)))
        .into();
        want.sort();
        assert_eq!(stored, want, "the keys and runs the writers put");
    }
}
