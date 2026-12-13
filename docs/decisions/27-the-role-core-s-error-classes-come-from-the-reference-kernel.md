# The role core's error classes come from the reference kernel's code
Area: Simulation rig

`roles::classify(error, moved)` classifies every verb error of a role step in one function. By the rule of
OQ4, a value enters a class only as the reference kernel returns it, read in its verb bodies on the base of
this change, and every other value falls to the wildcard arm, which fails the case with the failure id
`unclassified-error` and names the value.

| Class | `KernelError` value | Where the reference kernel returns it |
|---|---|---|
| `Refused`, the refusals the contract names | `Denied(Read)`, `Denied(Publish)`, `LeaseLost`, `LeaseHeld`, `TaskCancelled`, `OutcomeUnknown`, `SourceUnreadable` | `Denied(Publish)` and `TaskCancelled` and `OutcomeUnknown` from `dispatch`'s mark, `Denied(Read)` from `read`; `LeaseLost` from `commit_error` on the store's `Fenced`; `LeaseHeld` from `claim`; `SourceUnreadable` from `intake` after a failed read |
| `Unavailable`, an unavailable port | `Unavailable` | `unavailable` for a failed store read, blob call, acknowledgement or lookup; `commit_error` for a commit's `Unavailable`; `delivery_outcome` for a destination's `Unavailable`; `unpack` for a row of another record variant |
| `Absent`, an absent record | `NotFound(key)` | `Kernel::fetch`, for every record a call names |
| `NotDue`, a timeout that is not due | `NotDue` | `settle_wait` with `Settlement::Timeout` while the store's clock stands before the deadline |
| `OutOfRange`, an id that cannot be minted | `OutOfRange` | `Kernel::mint` where the worker's clock lies past an id's time range |
| `Contended`, by the lead's answer to request `27-contended-class` | `Contended` | `Kernel::attempt`, after its eight plans of one transaction each met `Conflict` or found their reads moved; `commit_error` for a commit's `Conflict`; the lease check of a fenced verb, where its read of the task met another token and its fence commit then applied |
| `Moved`, where the caller says the state moved under the call | `IllegalTransition` | the conversion of `machines::Refused`: `Kernel::claim`, the one claim the role calls, on a task that is `Done` or `Cancelled`, and a park step whose open wait a nested settlement closed |

The reference kernel also returns `OutOfRange` for a fencing token at its largest value, a lease expiry with no
later store time and an operation with too few store versions left. A role step does not tell these apart from
an id that cannot be minted. `claim`, `dispatch` and an `intake` of one chunk refuse before any commit of the
call; an `intake` of several chunks can return `OutOfRange` after an earlier chunk committed, and a chunk can
have stored a blob before its mint failed. What the slot does next follows from the state the attempt saw, not
from the class: where the run's applied commits, the store's time, the pushes and the phase are unchanged, the
slot holds the attempt in its memory, and where an earlier chunk committed, the state moved and the slot holds
nothing. `IllegalTransition` has other causes in the kernel (a step on a task that is not
`Running`, a finish that would leave an operation unsent, a step that marks a completion before its wait), so it
enters `Moved` only where the caller read, after the call, that the record it needed stands in another state; a
claim reads that its task is `Done` or `Cancelled`, the two states from which the reference kernel's claim
refuses. `machines::task` allows the move to `Running` from `Pending`, `Running` and `Waiting`, so `Kernel::claim`
takes a parked task over once its lease has expired and returns no `IllegalTransition` for one. A claim
answered `IllegalTransition` while its task stands `Pending`, `Running` or `Waiting`, or stands absent, fails as
`unclassified-error`. A finish passes `moved` false: within one finish no slot moves the task
while its token stays, since a claim and a cancel each raise the token and meet the fence as `LeaseLost`, so
every `IllegalTransition` of a finish (an operation left unsent among them) fails as `unclassified-error`. `Denied(Oversight)` is no
answer of a role step's verbs and takes the wildcard arm. Every other value, `WrongTask`, `NotCorrelated`, `PayloadMissing`, `TooLarge`, `NotLeased`,
`Unproven(_)`, `Trace(_)`, `NotBuilt` and any value a later kernel adds to the `#[non_exhaustive]` enum, takes
the wildcard arm.

`Contended` is no value of the ticket's list, and the lead's answer to request `27-contended-class` gives it a
class: it is an answer of a correct kernel under the rig's nested steps, where every plan of one transaction
meets another slot's commit, and a red case there would be a defect of the rig. The class holds that one
variant. `roles::attempt` holds an attempt answered `Contended` in the slot's memory with the state the attempt
ended on, so the slot makes it again once that state moves: a commit of any slot, this slot's own included, a
move of the store's clock, a push or the change of phase. A slot that meets `Contended` again with nothing
changed in between makes no further attempt: its step ends. The rule that a run in which one
attempt is answered `Contended` without end is not live belongs to the engine's unit, ticket 28.
