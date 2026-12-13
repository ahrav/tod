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
`TooLarge`.

`settle_spend` takes no lease, and its one put of the settled row under `Version(v)` carries no fence and no
guard, so the worker that answered a request settles its hold after another worker's claim raised the task's
token. `scope` is the scope its reservation read. An absent row and a correlation id that matches no hold (a
repeat, an id never reserved, a hold of another scope's row) answer `Ok(())` with no commit, so a repeat after
`Unavailable` is safe; a `settled` past the range of `Cost` is `OutOfRange`; after `Contended` the hold stands.
The map from an outcome to a charge and the model path that reserves and settles are later units'.
