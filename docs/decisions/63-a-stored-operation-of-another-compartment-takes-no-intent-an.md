# A stored operation of another compartment takes no intent and proves no finish, and a registration is judged in its task's compartment
Area: Tasks, ledger and gate

This entry adds to two entries of this ticket, and each keeps its bytes: "Two rows the gate refuses" of "Two facts
on a task record what it took in and read, and `read` commits them"
(`63-two-facts-on-a-task-record-what-it-took-in-and-read-and-read.md`), and "Wait oracles match the compartment"
(`63-wait-oracles-match-the-compartment.md`). It records two rules that landed without an entry, and the rule for a
finish that stands with them; the finish rule landed ahead of this entry too. It also adds one cause to the
`WrongTask` list of "The reference kernel's verb bodies" (`11-the-reference-kernel-s-verb-bodies.md`), which names
an operation of another task, and one condition to the `Evidence` stage of "The staged finish, a completion beside
its settled wait, and a handled mark that names its continuation"
(`58-the-staged-finish-a-completion-beside-its-settled-wait-and-a.md`); both keep their bytes.

**The row.** An operation's id derives from its task's compartment, and `plan_effect`, the one place that builds
an operation, builds it in its task's compartment. A row whose `compartment` differs from the compartment of the
task whose derived id it stands under, or whose `task` field names, is therefore created by no kernel verb from
consistent records, and it is not the action that the task requested. An outcome may still be stored on such a
row: `store_outcome`, which `record_receipt`, `reconcile` and `reconcile_task` reach, puts a new version of the row
and keeps its compartment, so a `Confirmed` state stored that way proves no finish. "Two rows the gate refuses"
records the dispatch mark's `WrongTask` for it. The kernel now treats the row the same way at three places: the
mark, the intent and the finish.

**The intent.** `request_effect` and a continuing or parking `commit_step` answer `WrongTask` where the stored
operation under an effect's derived id stands in a compartment other than the task's, in every state of that row.
The check stands in `stored_operation`, the row load both verbs share. In `request_effect` it follows the fence
and stands ahead of the answer for a row past its mark, of the `IllegalTransition` of a task that is not
`Running` and of `plan_effect`. In `commit_step` it follows the step's waits, its handled events, the
continuation rule, the park's witness and the task's edge, and the step loads and checks the row of every effect
before `plan_effect` stores the first payload, so a step refused for such a row has put no payload in that plan.
The reason: before this rule `plan_effect` replaced the task, the scope and the payload of such an `Intended` row
and kept its compartment, and `request_effect` answered `Ok` with the id of such a row past its mark. Either way
the caller held an id that `dispatch` refuses, and a payload of the task's compartment stood under a row of
another.

**The finish.** The `Evidence` stage counts an operation where it is `Confirmed` and its `compartment` is the
finishing task's. The condition holds on both reads of the stage: the walk of the task's operations through
`OperationTask`, and the lookup of each effect the step names by its derived id. A finish over a `Confirmed` row
of another compartment, named or unnamed, answers `Unproven(Evidence)` and commits nothing, so the task stays
`Running`. The answer is the stage's own, and the order of `commit_step` in the staged-finish entry stands as
written: the wait check first, then `Evidence`, then `ProtectedCheck`. `WrongTask` was weighed for the finish and
left, because the walk reads rows that no effect of the step names and the stage already has one answer for a row
that is no evidence. A `Confirmed` operation of another task that serves the same finding in the same compartment
still counts for a named effect, as the staged-finish entry records: the stage compares compartments, and it
compares no task ids and no scopes. The reason for the rule: a receipt on a row of another compartment records a
send that the finishing task's compartment did not make, so the finish would close the task on evidence that the
mark and the intent refuse. The condition establishes the row's compartment alone. It says nothing on whether the
receipt or another stored field of the row is authentic.

The cases stand in `crates/tod-kernel/tests/verbs.rs`:
`a_dispatch_refuses_an_operation_of_another_compartment_before_a_lookup_or_a_payload_read`,
`an_intent_over_a_stored_operation_of_another_compartment_is_refused_before_any_payload_put` and
`a_finish_counts_a_confirmed_operation_of_its_own_compartment_alone`.

**The registration premise.** The registration rule of the simulation rig (`registration` in
`crates/tod-sim/src/slot.rs`) takes the compartment that a pending completion must hold from the lease's task row
in the start snapshot. "Wait oracles match the compartment" says that only the event in the wait's compartment
can complete a wait; for this one rule the compartment is now the registering task's, read before the call. The
reason: the stored wait is a row that the kernel under test wrote, so a kernel that stored the wait in another
compartment removed its own premise and escaped I3.b. Where the start snapshot holds no row of the lease's task,
an event of any compartment matches, which is the premise the rule held before this ticket, so a snapshot without
the row loses no check that stood then. A lease names a task whose row a claim read, and a transaction holds
puts, checks and a fence and no removal, so a start snapshot taken behind the claim holds that row and takes the
first form. The fallback is a rule of this oracle alone. It keeps the correlation id, the `Pending` status, the
task binding and the new wait as conditions, and it admits no settlement across compartments in the kernel. The
final-snapshot matches of `end_waits` and `lost_completion_pending` in `crates/tod-core/src/predicates/end.rs`
keep the stored wait's compartment.
