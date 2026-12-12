# The role core's error classes come from the reference kernel's code
Area: Simulation rig

`roles::classify(error, moved)` classifies every verb error of a role step in one function. By the rule of
OQ4, a value enters a class only as the reference kernel returns it, read in its verb bodies on the base of
this change, and every other value falls to the wildcard arm, which fails the case with the failure id
`unclassified-error` and names the value.

| Class | `KernelError` value | Where the reference kernel returns it |
|---|---|---|
| `Refused`, the refusals the contract names | `Denied(_)`, `LeaseLost`, `LeaseHeld`, `TaskCancelled`, `OutcomeUnknown`, `SourceUnreadable` | `Denied(Publish)` and `TaskCancelled` and `OutcomeUnknown` from `dispatch`'s mark, `Denied(Read)` from `read`; `LeaseLost` from `commit_error` on the store's `Fenced`; `LeaseHeld` from `claim`; `SourceUnreadable` from `intake` after a failed read |
| `Unavailable`, an unavailable port | `Unavailable` | `unavailable` for a failed store read, blob call, acknowledgement or lookup; `commit_error` for a commit's `Unavailable`; `delivery_outcome` for a destination's `Unavailable`; `unpack` for a row of another record variant |
| `Absent`, an absent record | `NotFound(key)` | `Kernel::fetch`, for every record a call names |
| `NotDue`, a timeout that is not due | `NotDue` | `settle_wait` with `Settlement::Timeout` while the store's clock stands before the deadline |
| `OutOfRange`, an id that cannot be minted | `OutOfRange` | `Kernel::mint` where the worker's clock lies past an id's time range |
| `Moved`, where the caller says the state moved under the call | `IllegalTransition` | the conversion of `machines::Refused`: `claim` on a task that left `Pending` and `Running`, and a park step whose open wait a nested settlement closed |

The reference kernel also returns `OutOfRange` for a fencing token at its largest value, a lease expiry with no
later store time and an operation with too few store versions left. A role step does not tell these apart from
an id that cannot be minted: each comes before any commit of its call, so the attempt changed nothing and the
slot holds it in its memory. `IllegalTransition` has other causes in the kernel (a step on a task that is not
`Running`, a finish that would leave an operation unsent, a step that marks a completion before its wait), so it
enters `Moved` only where the caller read, after the call, that the record it needed stands in another state; a
claim reads that its task is no longer `Pending` or `Running`, a finish that its task is no longer `Running`.
Every other value, `Contended`, `WrongTask`, `NotCorrelated`, `PayloadMissing`, `TooLarge`, `NotLeased`,
`Unproven(_)`, `Trace(_)`, `NotBuilt` and any value a later kernel adds to the `#[non_exhaustive]` enum, takes
the wildcard arm. `Contended` is the one of these that
a correct kernel can return under the rig's nested steps, when every plan of one transaction meets another
slot's commit; the class stays as the ticket lists it until the lead rules on request `27-contended-class`.
