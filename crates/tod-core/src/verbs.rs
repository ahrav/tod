//! The kernel verbs take and return these types; `LEASE_TERM_MS` and `NOTE_CHAIN_DEPTH` bound a claim and a read,
//! `RESTART_BOUND` and the `REST_*` figures pace a task's grants between committed steps,
//! and `SANDBOX_TERM_MS` and `QUESTION_TERM_MS` bound a tool call's sandbox and a question's wait. Lease expiry
//! and wait deadlines use the record store's clock.

use crate::ports::model_access::{ModelRecovery, StopReason};
use crate::ports::sandbox::Presence;
use crate::records::{
    CancelRule, ContentHash, CorrelationId, Cost, DestinationId, EffectKind, EventId, FencingToken,
    GoalVersion, InstructionVersion, IntakeFailure, Key, ModelVersion, NoteId, Operation, Position,
    ScopeId, Statement, Task, TaskId, Timestamp, Trigger, Wait, WaitState,
};

/// The length of a lease, in milliseconds of the record store's clock.
pub const LEASE_TERM_MS: u64 = 30_000;

/// `NOTE_CHAIN_DEPTH` limits citations per path from the requested note.
pub const NOTE_CHAIN_DEPTH: usize = 8;

pub const RESTART_BOUND: u32 = 8;

/// For `count < RESTART_BOUND + REST_BASE_RESTS`, `rest_ms` returns `REST_TERMS * LEASE_TERM_MS`.
pub const REST_TERMS: u64 = 10;

/// The number of counts from `RESTART_BOUND` whose rest is `REST_TERMS` lease terms.
pub const REST_BASE_RESTS: u32 = 2;

/// The longest rest, in lease terms.
pub const REST_CEILING_TERMS: u64 = 320;

#[must_use]
pub fn rest_ms(count: u32) -> u64 {
    let doublings = count.saturating_sub(RESTART_BOUND + REST_BASE_RESTS - 1);
    let terms = REST_TERMS.saturating_mul(2_u64.saturating_pow(doublings));
    terms.min(REST_CEILING_TERMS) * LEASE_TERM_MS
}

/// The time limit a provisioned sandbox takes, in milliseconds of the record store's clock past the call that
/// provisions it: a working figure with no measurement behind it.
pub const SANDBOX_TERM_MS: u64 = 3_600_000;

/// How long a question's wait stands open before its timeout may settle it, in milliseconds of the record
/// store's clock: a working figure with no measurement behind it.
pub const QUESTION_TERM_MS: u64 = 86_400_000;

/// The version of the encoding that a call note id's draw hashes.
const CALL_NOTE_ENCODING: u8 = 1;

/// The call whose wait a call note cites, with the code that the note id's digest hashes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CallKind {
    /// A tool call of `run_tool`.
    Tool,
    /// A question of `ask_person`.
    Question,
}

impl CallKind {
    /// The code a call note id's draw hashes. A code never changes and is never reused.
    #[must_use]
    pub const fn code(self) -> u8 {
        match self {
            Self::Tool => 16,
            Self::Question => 17,
        }
    }
}

/// The id of the call note of `kind` that cites the wait `correlation` created at `created_at`:
/// `NoteId::mint(created_at, draw)`, `None` where `created_at` passes 2^48 - 1 ms. The draw is the first 16 bytes,
/// as a big-endian number, of the BLAKE3 digest of the version byte 1 and then two fields, each as its length in
/// 8 little-endian bytes and its bytes: the kind's code; and the wait's record kind code followed by its key
/// bytes, the correlation id's 16 bytes. This is the framing of an alert id, and the codes stand apart from the
/// alert kinds' codes. Nothing of the call's input or text enters the id.
#[must_use]
pub fn call_note_id(
    kind: CallKind,
    correlation: CorrelationId,
    created_at: Timestamp,
) -> Option<NoteId> {
    let mut hasher = blake3::Hasher::new();
    hasher.update(&[CALL_NOTE_ENCODING]);
    let mut field = |bytes: &[u8]| {
        hasher.update(&(bytes.len() as u64).to_le_bytes());
        hasher.update(bytes);
    };
    field(&[kind.code()]);
    let wait = Key::Wait(correlation);
    let mut keyed = vec![wait.kind().code()];
    keyed.extend_from_slice(&wait.to_bytes());
    field(&keyed);
    let digest = hasher.finalize();
    let mut head = [0; 16];
    head.copy_from_slice(&digest.as_bytes()[..16]);
    NoteId::mint(created_at, u128::from_be_bytes(head))
}

/// One job of a task as `Kernel::jobs` reports it: the correlation id of its open tool wait, the hash of the
/// command its call note holds, and the sandbox's probe of the job.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JobReport {
    pub job: CorrelationId,
    pub command: ContentHash,
    pub presence: Presence,
}

impl JobReport {
    #[must_use]
    pub const fn new(job: CorrelationId, command: ContentHash, presence: Presence) -> Self {
        Self {
            job,
            command,
            presence,
        }
    }
}

/// A read of a job's log as `Kernel::job_log` returns it: the job the bytes come from, as data beside them, the
/// bytes as the sandbox holds them, and `next`, the offset where the next read starts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JobOutput {
    pub job: CorrelationId,
    pub bytes: Vec<u8>,
    pub next: u64,
}

impl JobOutput {
    #[must_use]
    pub const fn new(job: CorrelationId, bytes: Vec<u8>, next: u64) -> Self {
        Self { job, bytes, next }
    }
}

/// The lease a claim grants on `task`, under fencing token `token`, until store time `expires_at`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Lease {
    pub task: TaskId,
    pub token: FencingToken,
    pub expires_at: Timestamp,
}

impl Lease {
    #[must_use]
    pub fn new(task: TaskId, token: FencingToken, expires_at: Timestamp) -> Self {
        Self {
            task,
            token,
            expires_at,
        }
    }
}

/// The host's policy for a run's model turns. `instructions` names the policy as a whole, so a changed
/// `instruction_text` or `max_output` is a changed version. The instruction text is the request's part before
/// its first breakpoint, and a run supplies none of these values.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelPolicy {
    pub model: ModelVersion,
    pub instructions: InstructionVersion,
    pub instruction_text: Vec<u8>,
    /// The output limit in the model adapter's unit.
    pub max_output: u32,
}

impl ModelPolicy {
    #[must_use]
    pub fn new(
        model: ModelVersion,
        instructions: InstructionVersion,
        instruction_text: Vec<u8>,
        max_output: u32,
    ) -> Self {
        Self {
            model,
            instructions,
            instruction_text,
            max_output,
        }
    }
}

/// The host's policy for a run's provider calls. `instructions` names the policy as a whole, so a changed
/// `max_output` is a changed version.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderPolicy {
    pub model: ModelVersion,
    pub instructions: InstructionVersion,
    pub max_output: u32,
}

impl ProviderPolicy {
    #[must_use]
    pub fn new(model: ModelVersion, instructions: InstructionVersion, max_output: u32) -> Self {
        Self {
            model,
            instructions,
            max_output,
        }
    }
}

/// Outcome of a `model_call` or `provider_call`. `charge` records the amount settled against the hold, or
/// the hold's amount where the settle failed. `OverLimit` is a quote above the caller's limit, with nothing
/// written and nothing sent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ModelOutcome {
    Answered {
        output: Vec<u8>,
        stop: StopReason,
        charge: Cost,
    },
    Faulted {
        recovery: ModelRecovery,
        charge: Cost,
    },
    OverLimit,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Work {
    pub claimable: Vec<TaskId>,
    pub due: Vec<DueWait>,
}

impl Work {
    #[must_use]
    pub fn new(claimable: Vec<TaskId>, due: Vec<DueWait>) -> Self {
        Self { claimable, due }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DueWait {
    pub correlation_id: CorrelationId,
    pub offer: Settlement,
}

impl DueWait {
    #[must_use]
    pub fn new(correlation_id: CorrelationId, offer: Settlement) -> Self {
        Self {
            correlation_id,
            offer,
        }
    }
}

#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct WakeContext {
    pub task: Task,
    pub goal_versions: Vec<GoalVersion>,
    pub operations: Vec<Operation>,
    pub waits: Vec<Wait>,
    pub pending_events: Vec<EventId>,
}

impl WakeContext {
    #[must_use]
    pub fn new(
        task: Task,
        goal_versions: Vec<GoalVersion>,
        operations: Vec<Operation>,
        waits: Vec<Wait>,
        pending_events: Vec<EventId>,
    ) -> Self {
        Self {
            task,
            goal_versions,
            operations,
            waits,
            pending_events,
        }
    }
}

#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct Step {
    pub handled: Vec<EventId>,
    pub waits: Vec<WaitRequest>,
    pub effects: Vec<EffectRequest>,
    pub then: StepEnd,
}

impl Step {
    #[must_use]
    pub fn new(
        handled: Vec<EventId>,
        waits: Vec<WaitRequest>,
        effects: Vec<EffectRequest>,
        then: StepEnd,
    ) -> Self {
        Self {
            handled,
            waits,
            effects,
            then,
        }
    }
}

#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
pub enum StepEnd {
    Continue,
    Park,
    Finish,
}

/// `correlation_id` identifies the awaited event. The wait can time out once `RecordStore::now` reaches
/// `deadline`.
#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct WaitRequest {
    pub correlation_id: CorrelationId,
    pub trigger: Trigger,
    pub deadline: Timestamp,
    pub cancel_rule: CancelRule,
}

impl WaitRequest {
    #[must_use]
    pub fn new(
        correlation_id: CorrelationId,
        trigger: Trigger,
        deadline: Timestamp,
        cancel_rule: CancelRule,
    ) -> Self {
        Self {
            correlation_id,
            trigger,
            deadline,
            cancel_rule,
        }
    }
}

/// `Timeout` can settle a wait when `RecordStore::now` reaches the wait's deadline.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Settlement {
    Completion(EventId),
    Timeout,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum SettleOutcome {
    Settled,
    AlreadySettled(WaitState),
    NotRegistered,
}

#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct ToolRequest {
    pub input: Vec<u8>,
}

impl ToolRequest {
    #[must_use]
    pub fn new(input: Vec<u8>) -> Self {
        Self { input }
    }
}

#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct EffectRequest {
    pub kind: EffectKind,
    pub destination: DestinationId,
    pub payload: Vec<u8>,
}

impl EffectRequest {
    #[must_use]
    pub fn new(kind: EffectKind, destination: DestinationId, payload: Vec<u8>) -> Self {
        Self {
            kind,
            destination,
            payload,
        }
    }
}

/// A run's request to change the record at `target`, a scope or a judge record, with the change as opaque
/// `payload` bytes. `Kernel::propose_change` takes it, and the host judges it from stored records.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChangeRequest {
    pub target: Key,
    pub payload: Vec<u8>,
}

impl ChangeRequest {
    #[must_use]
    pub fn new(target: Key, payload: Vec<u8>) -> Self {
        Self { target, payload }
    }
}

/// For a `Done` task whose finding has one owner `audits` link, `Kernel::audit` counts a `Verified` or
/// `Disputed` claim on that finding when the first entry of its evidence is the link's blob.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum AuditOutcome {
    /// The audit still needs a finding, a unique link with one blob, or a result on that copy.
    Due,
    /// The link's result is `Verified`: the audit upheld the pass.
    Upheld,
    /// The link's result is `Disputed`: the audit caught the pass.
    Caught,
}

/// The gate rule that denies a task's send to a destination. `Kernel::publish_denial` derives it from the
/// stored rows on demand.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Denial {
    /// `Hold` reports that the task row holds both `exposed` and `read_private`.
    Hold,
    /// `scope` is the first scope, walking from the task's own scope toward the root, whose publish set lacks
    /// the destination. `allowed` is the intersection of the publish sets of the whole chain, in strictly
    /// ascending order. `allowed` is empty when the scopes share no publish destination.
    Publish {
        scope: ScopeId,
        allowed: Vec<DestinationId>,
    },
    /// The read returns `Chain` if the walk encounters a missing or malformed scope, revisits a scope, or
    /// reaches [`ScopeId::STORE`]. A hold or a pause of the store's scope takes precedence over `Chain`.
    Chain,
    /// If the store's scope row has the store's record shape and a `paused_at` time, `scope` is
    /// [`ScopeId::STORE`]. Otherwise `scope` is the first scope of the task's resolved chain, from the task's own
    /// scope toward the root, with a `paused_at` time.
    Paused { scope: ScopeId },
}

#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct Question {
    pub text: Statement,
}

impl Question {
    #[must_use]
    pub fn new(text: Statement) -> Self {
        Self { text }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IntakeHealth {
    pub state: HealthState,
    pub position: Position,
    pub checked_at: Option<Timestamp>,
    pub last_failure: Option<IntakeFailure>,
    pub pending: usize,
    pub oldest_pending_at: Option<Timestamp>,
}

impl IntakeHealth {
    #[must_use]
    pub fn new(state: HealthState, position: Position, pending: usize) -> Self {
        Self {
            state,
            position,
            checked_at: None,
            last_failure: None,
            pending,
            oldest_pending_at: None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum HealthState {
    Stale,
    Unreadable,
    Busy,
    Quiet,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IntakeOutcome {
    pub stored: Vec<EventId>,
    /// For each `intake` call, the events it stored plus `duplicates` equal the deliveries the call consumed: a
    /// repeat of a key inside one read counts as a duplicate, as a repeat of a stored key does.
    pub duplicates: usize,
    pub position: Position,
}

impl IntakeOutcome {
    #[must_use]
    pub fn new(stored: Vec<EventId>, duplicates: usize, position: Position) -> Self {
        Self {
            stored,
            duplicates,
            position,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        CallKind, HealthState, IntakeHealth, LEASE_TERM_MS, NOTE_CHAIN_DEPTH, QUESTION_TERM_MS,
        REST_BASE_RESTS, REST_CEILING_TERMS, REST_TERMS, RESTART_BOUND, SANDBOX_TERM_MS,
        call_note_id, rest_ms,
    };
    use crate::records::{CorrelationId, NoteId, Position, Timestamp};

    /// Every variant of `$enum`, listed through a match with no wildcard, so a new variant fails to compile
    /// until the list names it.
    macro_rules! every {
        ($enum:ident: $($kind:ident),+) => {{
            let listed = |kind: $enum| match kind {
                $($enum::$kind)|+ => kind,
            };
            [$(listed($enum::$kind)),+]
        }};
    }

    const CREATED: Timestamp = Timestamp::from_millis(1_700_000_000_000);

    fn known_wait() -> CorrelationId {
        CorrelationId::mint(CREATED, 0x0102_0304_0506_0708_090a)
            .expect("a time inside the id range")
    }

    fn hex(id: NoteId) -> String {
        format!("{id}")
    }

    #[test]
    fn the_call_terms_hold_the_working_figures() {
        assert_eq!(SANDBOX_TERM_MS, 3_600_000, "one hour of store time");
        assert_eq!(QUESTION_TERM_MS, 86_400_000, "one day of store time");
    }

    #[test]
    fn a_call_note_id_has_the_known_answers() {
        let wait = known_wait();
        assert_eq!(
            format!("{wait}"),
            "018bcfe568000102030405060708090a",
            "the wait's correlation id"
        );
        let tool = call_note_id(CallKind::Tool, wait, CREATED).expect("an id");
        let question = call_note_id(CallKind::Question, wait, CREATED).expect("an id");
        assert_eq!(hex(tool), "018bcfe5680074b861a79a327925de0e");
        assert_eq!(hex(question), "018bcfe56800657fe6e33085ec784fe1");
    }

    #[test]
    fn a_call_note_id_changes_with_each_input_alone() {
        let wait = known_wait();
        for kind in every!(CallKind: Tool, Question) {
            let id = call_note_id(kind, wait, CREATED);
            let other = CorrelationId::mint(CREATED, 0x0102_0304_0506_0708_090b).unwrap();
            assert_ne!(call_note_id(kind, other, CREATED), id, "a changed id");
            let later = Timestamp::from_millis(CREATED.as_millis() + 1);
            let moved = call_note_id(kind, wait, later).expect("an id");
            assert_ne!(Some(moved), id, "a changed creation time");
            assert_eq!(
                moved.to_bytes()[6..],
                id.expect("an id").to_bytes()[6..],
                "the creation time moves the id's time part alone"
            );
        }
        assert_ne!(
            call_note_id(CallKind::Tool, wait, CREATED),
            call_note_id(CallKind::Question, wait, CREATED),
            "a changed kind"
        );
        let past = Timestamp::from_millis(1 << 48);
        assert_eq!(call_note_id(CallKind::Tool, wait, past), None);
    }

    #[test]
    fn the_call_codes_stand_apart_from_the_alert_codes() {
        use crate::records::AlertKind;
        let alerts =
            every!(AlertKind: StaleIntake, OldWork, Pause, Budget, RestartBound, OperationUnheld);
        let calls = every!(CallKind: Tool, Question);
        for (index, call) in calls.iter().enumerate() {
            for other in &calls[index + 1..] {
                assert_ne!(call.code(), other.code(), "{call:?} and {other:?}");
            }
        }
        for call in calls {
            for alert in alerts {
                assert_ne!(call.code(), alert.code(), "{call:?} and {alert:?}");
            }
        }
    }

    #[test]
    fn the_bounds_hold_the_specified_values() {
        assert_eq!(
            LEASE_TERM_MS, 30_000,
            "30 seconds in store-clock milliseconds"
        );
        assert_eq!(NOTE_CHAIN_DEPTH, 8, "8 citations along one chain");
    }

    #[test]
    fn the_rest_of_a_count_doubles_from_ten_lease_terms_to_its_ceiling() {
        assert_eq!(
            (
                RESTART_BOUND,
                REST_TERMS,
                REST_BASE_RESTS,
                REST_CEILING_TERMS
            ),
            (8, 10, 2, 320),
            "the figures of the schedule"
        );
        for count in 0..=9 {
            assert_eq!(rest_ms(count), 10 * LEASE_TERM_MS, "count {count}");
        }
        for count in 10..=13 {
            let doubled = 2 * rest_ms(count - 1);
            assert_eq!(rest_ms(count), doubled, "count {count} doubles the rest");
        }
        assert_eq!(rest_ms(13), 160 * LEASE_TERM_MS, "count 13");
        for count in (14..=80).chain([u32::MAX]) {
            assert_eq!(rest_ms(count), 320 * LEASE_TERM_MS, "count {count}");
        }
        assert_eq!(rest_ms(8), 300_000, "the base rest in milliseconds");
        assert_eq!(rest_ms(14), 9_600_000, "the ceiling in milliseconds");
    }

    #[test]
    fn intake_health_starts_without_optional_evidence() {
        let health = IntakeHealth::new(HealthState::Busy, Position::START, 2);
        assert_eq!(
            (health.state, health.position, health.pending),
            (HealthState::Busy, Position::START, 2)
        );
        assert_eq!(
            (
                health.checked_at,
                health.last_failure,
                health.oldest_pending_at
            ),
            (None, None, None)
        );
        let seventh = Position::new(7).unwrap();
        for pending in [0, 3] {
            let expected = IntakeHealth {
                state: HealthState::Quiet,
                position: seventh,
                checked_at: None,
                last_failure: None,
                pending,
                oldest_pending_at: None,
            };
            let moved = IntakeHealth::new(HealthState::Quiet, seventh, pending);
            assert_eq!(moved, expected);
        }
    }
}
