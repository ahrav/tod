//! `bind` commits a task's first trace entry with the task. The commit that stores an operation's outcome
//! includes the receipt or error entry. If the commit settles an attempt left open, it also includes that
//! attempt's entry. An entry's id derives from its role, its task's id and its operation's id. A verb computes
//! the key of the task's first entry from the operation's `task` field, and the outcome's entries cite that key.
//! A commit that puts operations as `Intended` includes one `effect` entry, which names them and cites the same key.
//! Its id takes the version of the task's row that the commit replaces in the place of an operation's id. These six
//! roles are the verbs' own: `TraceLabel` gives a run's entries their ids, and `record_trace` stores any kind label.
//!
//! `docs/decisions/205-the-ids-the-run-and-the-payload-of-an-entry-a-verb-writes.md` specifies the id framing
//! and its known answers. `docs/decisions/205-each-error-a-verb-records-on-an-operation-has-a-class-and-a.md`
//! specifies the table of recorded errors.

use tod_core::ports::record_store::{Expect, Put, Record, Transaction};
use tod_core::records::{
    Cause, CompartmentId, ContentHash, ContentHasher, Cost, EventId, FaultClass, FaultCode, Key,
    OperationId, Outcome, PayloadRef, RunId, ScopeId, Task, TaskId, Timestamp, TraceEntry, TraceId,
    TraceKind,
};

/// The version byte that opens the digest input of every id this module derives. A stored entry's key follows
/// from this byte, the role texts and the framing of [`derive`], so a build that changes one of them derives
/// other keys for the same task and operation.
const ENCODING: u8 = 1;

const HOST_RUN: &str = "host-run";

/// The role text and the kind label of the entry that names the operations one commit puts as `Intended`.
const EFFECT: &str = "effect";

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
            Self::First => "bind",
            Self::Receipt => "receipt",
            Self::Unknown | Self::Failed | Self::LeftOpen => "send",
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
pub(crate) fn derive<T>(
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

/// `first_key` derives the key of the first entry of `task` from `task` alone.
pub(crate) fn first_key(task: TaskId) -> Key {
    Key::TraceEntry(entry_id(Role::First, task, None))
}

/// The id of the `effect` entry of the commit that replaces `task`'s row at `version`. The third hash field holds
/// `version` in 8 little-endian bytes.
pub(crate) fn effect_id(task: TaskId, version: u64) -> TraceId {
    derive(TraceId::mint, EFFECT, task, &version.to_le_bytes())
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

impl Place {
    pub(crate) const fn of(task: &Task) -> Self {
        Self {
            task: task.id,
            scope: task.scope,
            compartment: task.compartment,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Fact {
    First(EventId),
    Receipt(OperationId),
    Error(OperationId, Recorded),
}

#[deny(
    clippy::wildcard_enum_match_arm,
    clippy::match_wildcard_for_single_variants
)]
fn put(transaction: Transaction, place: Place, fact: Fact, at: Timestamp) -> Transaction {
    let task = place.task;
    let first = || first_key(task);
    let (role, operation, cause, outcome) = match fact {
        Fact::First(event) => (Role::First, None, Key::Event(event), Outcome::Completed),
        Fact::Receipt(operation) => (Role::Receipt, Some(operation), first(), Outcome::Completed),
        Fact::Error(operation, error) => (row(error).2, Some(operation), first(), failed(error)),
    };
    let id = entry_id(role, task, operation);
    let named = operation.map(Key::Operation).into_iter().collect();
    let of = (id, role.label(), cause);
    put_entry(transaction, place, of, (named, Some(outcome)), at)
}

fn put_entry(
    transaction: Transaction,
    place: Place,
    (id, label, cause): (TraceId, &'static str, Key),
    (inputs, outcome): (Vec<Key>, Option<Outcome>),
    at: Timestamp,
) -> Transaction {
    let Place {
        task,
        scope,
        compartment,
    } = place;
    let payload = PayloadRef::Stored(ContentHash::of(&[]));
    let cost = Cost::from_billionths(0);
    let run = host_run(task);
    let label = kind(label);
    let mut entry = TraceEntry::new(id, task, run, label, payload, cost, scope, compartment, at);
    entry.cause = Cause::By(cause);
    entry.inputs = inputs;
    entry.outcome = outcome;
    transaction.put(Record::TraceEntry(entry), Expect::Absent)
}

/// Adds the entry that names the operations `transaction` puts, in put order, where it puts one. The commit replaces
/// the task's row at `version`. `created_at` is the latest `created_at` of these operations: a clock reading of the
/// same plan where one is new, and else the time, ahead of this commit, at which the youngest was first stored.
pub(crate) fn put_effect(transaction: Transaction, place: Place, version: u64) -> Transaction {
    let operation = |put: &Put| match put.record() {
        Record::Operation(held) => Some((Key::Operation(held.id), held.created_at)),
        _ => None,
    };
    let puts = transaction.puts().iter().filter_map(operation);
    let (named, times): (Vec<Key>, Vec<Timestamp>) = puts.unzip();
    let Some(at) = times.into_iter().max() else {
        return transaction;
    };
    let task = place.task;
    let of = (effect_id(task, version), EFFECT, first_key(task));
    put_entry(transaction, place, of, (named, None), at)
}

pub(crate) fn put_first(
    transaction: Transaction,
    place: Place,
    event: EventId,
    at: Timestamp,
) -> Transaction {
    put(transaction, place, Fact::First(event), at)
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
    let error = |error| Fact::Error(operation, error);
    let (left_open, fact) = match reply {
        Reply::Receipt { left_open } => (left_open, Fact::Receipt(operation)),
        Reply::Refused => (false, error(Recorded::Refused)),
        Reply::RefusedNotFinal => (true, error(Recorded::RefusedNotFinal)),
        Reply::NoValidAnswer { left_open } => (left_open, error(Recorded::NoValidAnswer)),
    };
    let transaction = if left_open {
        put(transaction, place, error(Recorded::LeftOpen), at)
    } else {
        transaction
    };
    put(transaction, place, fact, at)
}

#[cfg(test)]
mod tests {
    use tod_core::ports::record_store::{Record, Transaction};
    use tod_core::records::{
        Cause, CompartmentId, ContentHash, DestinationId, EffectKind, EventId, FaultClass,
        FaultCode, Key, OperationId, Outcome, ScopeId, Serves, TaskId, Timestamp,
    };

    use super::{
        Place, Recorded, Reply, Role, effect_id, entry_id, failed, host_run, kind, put_first,
        put_outcome, row,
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

    macro_rules! table {
        ($( ($($case:tt)*) => $want:expr ),* $(,)?) => {{
            let check = |case| match case {
                $( $($case)* => {} )*
            };
            [$( {
                let case = $($case)*;
                check(case);
                (case, $want)
            } ),*]
        }};
    }

    /// `place!` writes each arm's pattern and the variant its `slot` checks from one token.
    macro_rules! place {
        ($error:expr; $($variant:ident => $at:literal),* $(,)?) => {
            match $error {
                $( Recorded::$variant => const { slot(Recorded::$variant, $at) }, )*
            }
        };
    }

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
        place!(error; Refused => 0, RefusedNotFinal => 1, NoValidAnswer => 2, LeftOpen => 3)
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
        let labels = table![
            (Role::First) => "bind",
            (Role::Receipt) => "receipt",
            (Role::Unknown) => "send",
            (Role::Failed) => "send",
            (Role::LeftOpen) => "send",
        ];
        for (role, label) in labels {
            let held = kind(role.label());
            assert_eq!(held.as_str(), label, "the kind label of {role:?}");
        }
    }

    fn entries(transaction: &Transaction) -> (Vec<(String, String, String)>, Vec<Cause>) {
        let (mut found, mut causes) = (Vec::new(), Vec::new());
        for put in transaction.puts() {
            let Record::TraceEntry(entry) = put.record() else {
                panic!("a writer put {:?}", put.record());
            };
            let fact = match &entry.outcome {
                Some(Outcome::Failed { code, .. }) => String::from(code.as_str()),
                _ => String::from(entry.kind.as_str()),
            };
            found.push((fact, entry.id.to_string(), entry.run.to_string()));
            causes.push(entry.cause.clone());
        }
        found.sort();
        (found, causes)
    }

    #[test]
    fn the_derived_ids_keep_their_known_answers() {
        const FIRST: &str = "01a3185c500093a93fd61d6bdaf3a12b";
        const RECEIPT: &str = "01a3185c50000cc0fd5f46dc2cb18499";
        const UNKNOWN: &str = "01a3185c50005ecdcc38cafd5450e997";
        const FAILED: &str = "01a3185c5000851cc8f19fa0f07c06d4";
        const LEFT_OPEN: &str = "01a3185c50009a516a56db7a2232ae86";
        const EFFECT: &str = "01a3185c5000e8be8c4afed24ac50e31";
        const RUN: &str = "01a3185c50000bfcf2aae1b8b866141e";
        let at = Timestamp::from_millis(1_800_000_000_000);
        let task = TaskId::mint(at, 0x7a5c).expect("a task id inside the range");
        let scope = ScopeId::mint(at, 0x5c0e).expect("a scope id inside the range");
        let kind = EffectKind::new("comment").expect("an effect kind");
        let to = DestinationId::new("tracker").expect("a destination");
        let compartment = CompartmentId::of(scope);
        let operation = OperationId::derive(compartment, task, Serves::Goal, &kind, &to);
        let ids = table![
            (Role::First) => FIRST,
            (Role::Receipt) => RECEIPT,
            (Role::Unknown) => UNKNOWN,
            (Role::Failed) => FAILED,
            (Role::LeftOpen) => LEFT_OPEN,
        ];
        for (role, want) in ids {
            let of = (role != Role::First).then_some(operation);
            let id = entry_id(role, task, of).to_string();
            assert_eq!(id, want, "the {role:?} id of {task} and {operation:?}");
        }
        let effect = effect_id(task, 0x0102).to_string();
        assert_eq!(effect, EFFECT, "the effect id of {task} at version 258");
        assert_eq!(host_run(task).to_string(), RUN, "the host run of {task}");

        let frame: [u8; 46] = [
            0x01, 0x05, 0, 0, 0, 0, 0, 0, 0, b'f', b'i', b'r', b's', b't', 0x10, 0, 0, 0, 0, 0, 0,
            0, 0x01, 0xa3, 0x18, 0x5c, 0x50, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0x7a, 0x5c, 0, 0, 0, 0, 0,
            0, 0, 0,
        ];
        let digest = ContentHash::of(&frame);
        let first = entry_id(Role::First, task, None);
        let ids = (&first.to_bytes()[..6], &first.to_bytes()[6..]);
        let documented = (&task.to_bytes()[..6], &digest.as_bytes()[6..16]);
        let rule = "the first role's 46 documented input bytes";
        assert_eq!(ids, documented, "{rule}");

        let place = Place {
            task,
            scope,
            compartment,
        };
        let event = EventId::mint(at, 0xe7).expect("an event id inside the range");
        let first = put_first(Transaction::new(), place, event, at);
        let (found, causes) = entries(&first);
        let bind = (String::from("bind"), String::from(FIRST), String::from(RUN));
        assert_eq!(found, [bind], "the first entry's id and run");
        assert_eq!(
            causes,
            [Cause::By(Key::Event(event))],
            "the first entry's cause"
        );
        let Record::TraceEntry(first) = first.puts()[0].record() else {
            panic!("put_first puts a trace entry");
        };
        let cites = Cause::By(Key::TraceEntry(first.id));
        let replies = table![
            (Reply::Receipt { left_open: false }) => vec![("receipt", RECEIPT)],
            (Reply::Receipt { left_open: true }) => {
                vec![("receipt", RECEIPT), ("mark-without-outcome", LEFT_OPEN)]
            },
            (Reply::Refused) => vec![("destination-refused", FAILED)],
            (Reply::RefusedNotFinal) => vec![
                ("destination-refused-not-final", UNKNOWN),
                ("mark-without-outcome", LEFT_OPEN),
            ],
            (Reply::NoValidAnswer { left_open: false }) => {
                vec![("destination-no-valid-answer", UNKNOWN)]
            },
            (Reply::NoValidAnswer { left_open: true }) => vec![
                ("destination-no-valid-answer", UNKNOWN),
                ("mark-without-outcome", LEFT_OPEN),
            ],
        ];
        for (reply, want) in replies {
            let put = put_outcome(Transaction::new(), operation, place, reply, at);
            let (found, causes) = entries(&put);
            let want = want
                .into_iter()
                .map(|(fact, id)| (fact.into(), id.into(), RUN.into()));
            let mut want: Vec<(String, String, String)> = want.collect();
            want.sort();
            assert_eq!(found, want, "the ids and runs of {reply:?}");
            let rule = "each entry cites the first entry";
            assert!(
                causes.iter().all(|cause| *cause == cites),
                "{reply:?}: {rule}"
            );
        }
    }
}
