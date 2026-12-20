# An operator slot moves scope rows and the call rule admitted judges each bind and mark
Area: Simulation rig

The rig's ninth case, `sim::i4::a_bind_and_a_send_commit_under_the_stored_authority`, runs the kernel's `bind` and
`dispatch` beside a pause and a narrowed publish grant, and the third call rule of the rig, `admitted`, judges
each committed bind and mark against the scope rows stored after it. The case is evidence of that call rule and
of no graded clause of invariant 4 in the core.

**The operator's move is a host's commit.** The role `roles::operator::Operator` holds one slot. At each step it
moves one scope row by one commit of one put through `SlotContext::store()`, the slot's wrapped record store,
under the version it read (as absent for the store's scope where no row is stored), outside every verb mark. It
pauses the store's scope or a stored scope, or narrows a stored scope other than the store's by one fixture
destination, in the fault phase alone and only while a bind or a send is open; its next step restores the moved
row, in either phase. A stored pause or narrowing takes one of `MOVES` (6), and a read by the host after the
commit decides whether the move stood, which also covers an applied commit whose answer was lost. The pick is
the decision kind `KIND_OPERATE` (0x0600). The move goes through the slot's wrapped store, since the host's own
store passes no hook of the engine and the fault plan would not reach the move.

**Two new files.** `roles/operator.rs` holds the role and `scenarios/authority.rs` the case, whose shape
`I4_SHAPE` is `I2_SHAPE` with `operator: true`, so the operator's slot is the last slot of the `tasks` scenario's
build. No role of `roles/tasks.rs` commits as the host with no kernel verb, and later cases of this kind stand in
the new scenario file.

**`admitted`, the third call rule.** Beside the two rules of
`27-the-two-call-rules-judge-a-step-s-one-commit-and-a-registrat.md`, `slot::admitted(mark, after)` is a pure
function of a verb's mark and the snapshot after the commit applied. A `Dispatch` or a `Bind` mark counts one
premise. Clause `admitted.mark`, at the operation's key, fails where in `after` the store's scope holds a pause
time, the operation or its task is absent, the chain from the task's scope does not resolve, or a scope of the
chain holds a pause time or lacks the publish grant of the operation's destination. Clause `admitted.bind`, at
the event's key, fails where the store's scope holds a pause time, the event is absent, or the chain from the
event's scope resolves and a scope of it holds a pause time. The engine sets the rule in the hook `after` of
`impl Engine for Run`: at an applied commit under a `Dispatch(id)` mark whose puts hold operation `id` as
`Dispatched`, and at an applied commit under a `Bind` mark whose puts hold a task row. `Run::judge` folds the
rule's tally beside `evaluate`, with the oracle on alone, as for the two landed rules. A call of a slot with no
verb mark, the operator's own commit among them, sets no rule. The rule is the rig's and no predicate of the
core: `crates/tod-core/src/predicates/` holds no function that reads a pause time or a publish grant, and the
rule needs the verb's mark, which a function of one snapshot does not see.

**What the rule leaves unread.** The task row's `exposed` and `read_private` bits, which defer a send; a send to
the owner and its envelope; the delivery behind a mark; and a bind beside a chain that does not resolve, which
fails no bind, as the kernel's `bind` reads it.

**The sentence this entry changes** in `28-a-run-its-scenario-and-its-arrivals.md`: "`cases::all` joins the case
lists of the three scenario files in the order `burst`, `tasks`, `waits`". It now joins the four files' lists
in the order `burst`, `tasks`, `waits`, `authority`.

**The oracle's entry.** `28-the-oracle-after-each-change.md` says: "All judging goes through one public entry,
`engine::evaluate(report, ordinal, point)`, which the loop calls after a change and at a judged probe, the verdict
calls at the end, and which a case of the edited values calls with values of its own." After a change whose hook
`after` set the rule, `Run::judge` now folds the tally of `admitted` beside the one of `evaluate`. `evaluate`
stays the one public entry, and a `Point` carries no verb mark, so the case of the edited values holds no value of
the third rule; the tests of `slot::tests::rules` and `engine/tests.rs` judge it. A `Point` that carries the mark
would change `replay_cases.rs`, a file outside this ticket.

**The fixture's grant and the world's writes.** `27-the-world-holds-one-family-of-adapters-the-fixture-and-the-s.md`
says: "Every scope reads every compartment of the fixture and publishes to every destination, so a task's
effective authority grants each read and each publish." and "No other method of the world writes a record, so
from the first snapshot on the rig writes none." Both hold for the world itself. In a case whose shape sets
`operator`, the operator's commits through the slot's wrapped store also write scope rows after the first
snapshot: a pause sets a row's pause time, and a narrowing takes one fixture destination from one row's publish
set, until the operator's next step restores the row.

**The operator's targets.** The operator's pick lists its targets in plan order, as
`27-the-role-steps-share-one-set-of-rules-and-the-pump-is-the-fi.md` gives for every role: the store's scope, then
the root, then the scope of each fixture source in fixture order. Each source's `SourceCursor` row names its
scope, and the root is the first parent that one of those scope rows records. The trace holds the target's
ordinal and no id. `roles::operator::tests::two_worlds_that_mint_other_ids_list_the_same_targets_by_plan_ordinal`
holds the order: the world of seed 0 and the first world of seeds 1 to 63 whose scope rows stand in another key
order list the same targets by their place in the fixture.

**Three rows** that the table of `28-the-engine-s-witness-counters.md` gains:

| Counter | Counted where |
|---|---|
| `authority.mark_refused` | a port call of a slot inside a `Dispatch` mark that ended refused with a conflict on a scope key |
| `authority.bind_refused` | a port call of a slot inside a `Bind` mark that ended refused with a conflict on a scope key |
| `authority.store_refused` | a port call of a slot inside a `Dispatch` or a `Bind` mark that ended refused with a conflict on `Key::Scope(ScopeId::STORE)`, which the row of its verb also counts |

`the_first_run_with_a_refusal_on_the_store_s_scope_key_passes` in `crates/tod-sim/tests/authority.rs` finds the
first run of the case that counts `authority.store_refused` by `search::first_seed` over seeds 0 to 1,023 and
asserts that it passes.

The role counts `authority.paused`, `authority.narrowed` and `authority.restored` for each move that the host's
read after the commit finds stored. The tasks role counts `authority.bind_held` where the kernel's `bind` answers
`Ok(None)` and `authority.send_denied` where `dispatch` answers `Denied(Publish)`.

**The case's liveness bound.** `liveness::bound` holds no term for a scope row that the fault phase leaves moved.
Over seeds 0 to 1,023 at `a1fed951`, 22 runs of the case end the fault phase with a scope row still moved. The
largest count of port calls and role steps that acted with no port call in a run's liveness phase is 241, against
its bound of 332 (seed 653), and the thinnest margin between a run's count and its bound is 23 (201 of 224, seed
619), so no run stands within 2 of its bound.

**The test of the graded lines.** `each_listed_case_outside_the_burst_scenario_is_a_test_of_this_file` in
`crates/tod-sim/tests/tasks.rs` runs its own test binary with `--list --format terse`, drops each name that the
same listing with `--ignored` holds, and asserts that every case
of `tod_sim::cases::all()` is a case of `scenarios::burst::cases()`, whose graded tests stand in
`tests/intake.rs`, or a listed test of that binary. Its stated limit: the replay command
`TOD_SEED=<seed> cargo test -p tod-sim -- <case> --exact` still ends 0 for a case name typed wrong by hand, since
a filter that matches no test runs none.
