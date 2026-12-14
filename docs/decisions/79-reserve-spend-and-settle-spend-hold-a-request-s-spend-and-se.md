# reserve_spend and settle_spend hold a request's spend and settle it
Area: Kernel verbs

`reserve_spend(lease, correlation, amount)` and `settle_spend(scope, correlation, charge)` stand in the kernel
module `spend/`, per decision 11 of the runner's specification. One call of `reserve_spend` is one plan under the
kernel's `attempt`, and the first row that applies decides:

| # | The plan finds | Answer | Written |
|---|---|---|---|
| 1 | no task at the lease's task | `NotFound` of that key | nothing |
| 2 | the task is `Cancelled`, whatever the token | `TaskCancelled` | nothing |
| 3 | the stored token differs from the lease's | `LeaseLost` | nothing |
| 4 | an equal token and no holder | `NotLeased` | nothing |
| 5 | the task is not `Running` | `IllegalTransition` | nothing |
| 6 | no scope row at `Key::Scope(task.scope)` | `NotFound` of that key | nothing |
| 6a | a scope row that fails `Scope::is_well_formed` | `Unavailable` | nothing |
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
`TooLarge`. Rows 3 to 5 keep `renew`'s token-mismatch probe, which
`57-lease-renewal-the-work-queue-the-wake-context-and-a-cancel-t.md` describes: it is judged once, outside the
eight plans, and answers `LeaseLost`, `Contended` or `Unavailable` with no commit applied. Row 6a reads the scope
row's own cross-field rule, `scope` equal to `id`, before the row's cap or compartment is used.

Rows 9 and 10 judge a cap and a sum that the plan read apart: the scope row first, the spend row after it. Row 10's
commit checks the scope row's version, so a moved cap refuses it. Row 9 and an onset with no id commit nothing, so
before either answers the plan reads the scope row once more; where its version moved, the plan runs again from
fresh reads. An unchanged version shows that the cap and the spend row stood together when the spend row was read.

`settle_spend` takes no lease, and its one put of the settled row under `Version(v)` carries no fence and no
guard, so the worker that answered a request settles its hold after another worker's claim raised the task's
token. `scope` is the scope its reservation read. An absent row and a correlation id that matches no hold (a
repeat, an id never reserved, a hold of another scope's row) answer `Ok(())` with no commit; a `settled` past the
range of `Cost` is `OutOfRange`; after `Contended` the hold stands. A settle removes the hold that stands under its
correlation id, whichever reservation put it, so the verbs rest on a premise of their caller: a correlation id is
single use within a scope, and once its hold is settled no reservation of that scope uses it again. Under that
premise a repeat after `Unavailable` is safe; a reservation that reuses a settled id would lose its hold to a late
or repeated settle of the earlier request.
The map from an outcome to a charge and the model path that reserves and settles are later units'.
