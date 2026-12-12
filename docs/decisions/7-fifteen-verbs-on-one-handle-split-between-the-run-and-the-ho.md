# Fifteen verbs on one handle, split between the run and the host
Area: Kernel verbs

`Kernel`, in `crates/tod-kernel/src/lib.rs`, has the fifteen verbs of decision 8 of the specification as methods,
each returning `Result<T, KernelError>`, in six directory modules, each a `mod.rs`, because the measures select
changes by these directory names:

| Module | Verb | Takes | Returns |
|---|---|---|---|
| `intake/` | `intake` | `&SourceId`, `max: usize` | `IntakeOutcome` |
| `intake/` | `intake_health` | `&SourceId` | `IntakeHealth` |
| `router/` | `bind` | `EventId` | `Option<TaskId>` |
| `leases/` | `claim` | `TaskId` | `Lease` |
| `tasks/` | `commit_step` | `&Lease`, `Step` | `()` |
| `tasks/` | `register_wait` | `&Lease`, `WaitRequest` | `WaitState` |
| `tasks/` | `settle_wait` | `CorrelationId`, `Settlement` | `SettleOutcome` |
| `tasks/` | `cancel_task` | `TaskId` | `()` |
| `tasks/` | `run_tool` | `&Lease`, `ToolRequest` | `CorrelationId` |
| `ledger/` | `request_effect` | `&Lease`, `EffectRequest` | `OperationId` |
| `ledger/` | `dispatch` | `&Lease`, `OperationId` | `OperationState` |
| `ledger/` | `record_receipt` | `OperationId`, `Receipt` | `OperationState` |
| `ledger/` | `reconcile` | `OperationId` | `OperationState` |
| `ledger/` | `ask_person` | `&Lease`, `Question` | `CorrelationId` |
| `gate/` | `read` | actor `TaskId`, `&Key` | `Record` |

The run-side verbs, the ones a model session's run calls, are `read`, `commit_step`, `run_tool`,
`request_effect`, `register_wait` and `ask_person`; the other nine are the host's, which the host calls on an
event, a deadline or a receipt. The run-side verbs other than `read` take the lease, and every commit they make
carries its token. Of the host's verbs only `dispatch` takes a lease: it refuses a cancelled task first, then
fences its dispatch mark, so a stale token returns `LeaseLost` before any destination call. The other eight take
none, so a receipt, a reconcile, a settlement, intake, `bind`, a claim and a cancel land whoever holds the task. A verb takes a lease by reference and a request by value, and a kernel
handle keeps nothing between calls. `read` returns the record without its store version, because the gate
admits a record and the version is the store's concern.

At M0 every body returns `KernelError::NotBuilt` and writes nothing. One unit test of `tod-kernel` calls
`run_tool` and `ask_person`, which stay `NotBuilt` through the reference kernel, on fresh in-memory ports and
finds the store empty with no commit counted (A6); a second calls the other thirteen, with one arrival pushed
first, and finds the store empty, no commit counted, no send, the source unacknowledged and the arrival still
readable. The reference kernel edits or retires the second as its bodies land. The bodies read neither field of
`Kernel` nor any parameter, so the struct carries `#[expect(dead_code)]` and each module's `impl` block
`#[expect(unused_variables)]`, each with its reason; `run_tool` and `ask_person` stand in `impl` blocks of their
own, so the expectation of each other block lapses once the reference kernel's bodies read its parameters. An
`expect` warns once its lint no longer fires, so the reference kernel removes each one as it lapses.
`tod-kernel` depends on `tod-core` alone, and no file under `crates/tod-core/src/` names `tod_kernel` (C2).
