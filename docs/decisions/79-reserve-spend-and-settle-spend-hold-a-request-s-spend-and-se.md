# reserve_spend and settle_spend hold a request's spend and settle it
Area: Kernel verbs

`reserve_spend(lease, correlation, amount)` and `settle_spend(scope, correlation, charge)` stand in the kernel
module `spend/`, per decision 11 of the runner's specification. A call of `reserve_spend` runs under the kernel's
`attempt`, one plan an attempt and at most eight, and in each plan the first row that applies decides:

| # | The plan finds | Answer | Written |
|---|---|---|---|
| 1 | no task at the lease's task | `NotFound` of that key | nothing |
| 2 | the task is `Cancelled`, whatever the token | `TaskCancelled` | nothing |
| 3 | the stored token differs from the lease's | the probe's answer: `LeaseLost`, `Contended` or `Unavailable` | nothing |
| 4 | an equal token and no holder | `NotLeased` | nothing |
| 5 | the task is not `Running` | `IllegalTransition` | nothing |
| 6 | no scope row at `Key::Scope(task.scope)` | `NotFound` of that key | nothing |
| 6a | a scope row that fails `Scope::is_well_formed`, or at the store's key a row other than `Scope::store`'s shape | `Unavailable` | nothing |
| 7 | a hold under `correlation` | `IllegalTransition` | nothing |
| 8 | the sum plus `amount` at most the cap | the commit below, then `Ok(())` | the spend row |
| 9 | over the cap, and a note stands at the alert's id | `Denied(Budget)` | nothing, and no commit |
| 10 | over the cap, and no note stands | the alert's commit, then `Denied(Budget)` | the blob and the note |

Rows 1 to 5 are `renew`'s order. The plan reads the scope row with its store version `vs`, then the spend row by
one `get` of `Key::Spend(task.scope)` with its version `v`, and takes the store's time once; the cap is
`scope.budget.cap()`, and a new hold's `reserved_at` and a new row's `created_at` are that time. Row 8 commits
`fence(lease.task, lease.token)`, `check(Key::Scope(..), Version(vs))` and the put of the grown row under
`Absent` or `Version(v)`. It checks no task version: a renewal moves the task row, and a check of it would make
every renewal conflict with a reservation. The scope check makes a lowered cap that lands between the plan's read
and its commit refuse the commit, and the put's expectation orders two workers' reservations of one scope. Row 10
puts the alert's text into the blob store of the scope row's compartment and then commits the fence, the same
check and the note under `Absent`; a failed blob put is `Unavailable` in place of the denial, and the next refusal
tries again. A `Conflict` plans again from fresh reads, eight plans and then `Contended`; `Fenced` is `LeaseLost`;
`Unavailable` is returned with the outcome unknown; and `Invalid`, a row past the stored form's bound, is
`TooLarge`. Row 3 keeps `renew`'s token-mismatch probe, which
`57-lease-renewal-the-work-queue-the-wake-context-and-a-cancel-t.md` describes: the plan that finds the mismatch
commits a probe of a fence and a task-version check that never applies, and its `LeaseLost`, `Contended` or
`Unavailable` ends the call with no further plan. Rows 4 and 5 are judged from the task read alone. Row 6a reads the
scope row's own cross-field rule, `scope` equal to `id`, before the row's cap or compartment is used; at
`Key::Scope(ScopeId::STORE)` it requires the shape the gate's store read requires, `Scope::store` at the row's
own `created_at` and `paused_at`.

Rows 7, 9 and 10 judge the task, the cap and the sum from reads made apart: the task row first, then the scope row,
then the spend row. Row 10's commit carries the fence and checks the scope row's version, so a moved cap or a lost
lease refuses it. Every answer that commits nothing (row 7, row 9, an onset with no id, and a failed blob put of
row 10) first reads the task row and the scope row once more; where either version moved, the plan runs again from
fresh reads, so a lost lease or a cancellation answers by rows 1 to 5 and a raised cap admits the request. Unchanged
versions show that the task, the cap and the spend row stood together when the spend row was read. A renewal moves
the task row too and costs one more plan.

An admitted request of row 8 keeps a store version of the spend row for each hold to settle. The put takes one
version and each hold's settle one more, so the plan commits the put of the row at `v` (or of an absent row) only
where the version the put stores, `v + 1` or 1, plus the count of the grown row's holds, the new one among them,
stays at most `u64::MAX`; otherwise it answers `OutOfRange` with nothing written and no commit, after the second
read of the task row and the scope row that every answer that commits nothing takes. The ceiling is the record
store port's largest version, `u64::MAX`, past which `Expect::next` gives no version: the ceiling against which
`dispatch` keeps an operation the store versions its send needs (the ledger's `SEND_VERSIONS`). So every hold that
a reservation puts can settle, where a reservation that took the row's last version would leave each later settle a
conflict on every plan and its hold standing for good. The rule leaves one case: an adapter whose own ceiling
stands below the port's (the SQLite store's row version is a signed 64-bit number) is not known to the kernel,
and on it a row near that ceiling can still take its last version; a port item for a store's version ceiling is on
the lead's list for the contract's next freeze.

`settle_spend` takes no lease, and its one put of the settled row under `Version(v)` carries no fence and no
guard, so the worker that answered a request settles its hold after another worker's claim raised the task's
token. `scope` is the scope its reservation read. An absent row and a correlation id that matches no hold (a
repeat, an id never reserved, a hold of another scope's row) answer `Ok(())` with no commit; a `settled` past the
range of `Cost` is `OutOfRange`; after `Contended` this call has settled nothing, so the hold stands unless another
caller's settle of the same id removed it. A settle removes the hold that stands under its
correlation id, whichever reservation put it, so the verbs rest on a premise of their caller: a correlation id is
single use within a scope, and once its hold is settled no reservation of that scope uses it again. Under that
premise a repeat after `Unavailable` is safe; a reservation that reuses a settled id would lose its hold to a late
or repeated settle of the earlier request.
The map from an outcome to a charge and the model path that reserves and settles are later units'.
