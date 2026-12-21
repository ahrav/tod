# A size refusal of a bind, a mark and a finish is a refusal only beside a state inside the call that holds its ground
Area: Simulation rig

The rig's eleventh case, `sim::i4::a_size_refusal_rests_on_one_state_of_the_chain`, runs the shape of `sim::i4`
beside an operator that hangs scope rows under two ladders of scopes, and the roles judge the kernel's
`TooLarge` of a bind, a mark and a finish by the states of the store inside the call. The case is evidence of
the rig's own judgment of a refusal and of no graded clause of invariant 4 in the core.

**The ladders.** `world::Fixture` gains `ladders`, the rung count of each ladder. `World::try_new` mints the
rungs of each ladder behind the subjects and stores each rung as a scope row with the fixture's grant, each rung
the child of the next and the last rung the child of the root; no source's scope stands under a ladder at the
start. `World::ladders()` gives the rung ids of each ladder, from the rung farthest from the root to the root's
child. A fixture with no ladder draws no id and stores the records it stored before, and each of the six fixture
literals gains `ladders: Vec::new()`.

**The operator on ladders.** `Operator::on_span()` is the one constructor of an operator on ladders, and
`Role::step` sends it to `climb`. Row 0 is the first source's scope and row `k` is the last rung of ladder
`k - 1`. In the fault phase, while no row hangs, a hang puts row `k` under the first rung of ladder `k`: at most
`2 * MOVES` times while a bind or a send is open, and `MOVES` times more while none is open and a task runs.
While a row hangs, its restore under the root is a candidate in either phase. A span, one more candidate in the
fault phase alone and at most `MOVES` times, puts row 1 under the first rung of the second ladder while row 0
hangs and row 1 stands under the root, so one state of the store holds the source's scope, both ladders and the
root; the next two steps put row 0 and then row 1 back, and a span spends none of the hangs' counts. The pick
records under `KIND_OPERATE` the ordinal `2 * row` for a hang of row `row`, `2 * row + 1` for its restore and
`2 * rows.len()` for a span, and each move carries its ordinal from the candidate it was picked as. Each move is
one commit through the slot's wrapped store, as each move of
`424-an-operator-slot-moves-scope-rows-and-the-call-rule-admitted.md` is, and counts `ladder.hung_source`,
`ladder.hung_rung`, `ladder.spanned` or `ladder.unhung` where the host's read after the commit finds the row as
written. `scenarios::authority::LADDERS` is `[56, 6]`: with the source's scope under the first ladder its chain
holds 58 scopes, and behind a span 64.

**The window's general form.** `ports::Stage` names a ground's stage, `Protected` or `Size`, and `Engine::window`
and `SlotContext::window` take a stage. `slot::Ground` is one reason for a refusal as a test of one snapshot:
`Unproven(task)` holds where `protected` fails for the task. `TooLarge` tests a fixed count against the bound,
including the resolved chain length when the transaction guards a scope. `FinishWithWaits` counts the finish's
puts in the snapshot, as described below. `Walk { scope, least }` holds where the kernel's
walk from `scope` loads `least` scope rows or more: each row up to and including the first absent or ill-formed
one, ending ahead of a repeated scope and of the store's own scope, whether or not the chain resolves. The
engine holds a list of `Held`, one ground with its window, for each slot. At the start mark of a verb that
`slot::opens` names, a bind, a dispatch or a finishing step, with the oracle on, the start hook builds one
snapshot of the world, opens one `Held` for each ground that `slot::grounds` gives the verb there, and takes
that snapshot as the window's first state; every start mark removes the slot's earlier windows.  `Run::judge`
hands every open `Held` each snapshot it judges until the slot's next start mark: a state where the ground holds
sets `refused`, one where it does not sets `passed`, and a flag once set stays set. By the lead's ruling on
finding C13 of round 1 on pull request 435, the judge takes the open windows out of the engine's core in one
lock scope, tests their grounds against the snapshot with the lock released, and puts them back in a second
scope, so the engine holds no lock across a predicate. `Run`'s `window(slot, stage)` answers the window of the
slot's first `Held` of that stage. The cost is one snapshot of the world at each bind, dispatch and finishing
step with the oracle on, and no decision is drawn for it; with the oracle off no window opens.

**The grounds.** With `least(beside)` as `TRANSACTION_BOUND + 1 - beside`, `grounds` gives a `Bind` of a stored
event `Walk` from the event's scope with `least(4)`, 61 rows, since the kernel's bind counts the store's scope row
and the rows its walk loaded, the absent or ill-formed one where the walk stops among them, and refuses by size
where they and three puts pass the bound. A leased `Dispatch` gets `TooLarge` from the task's scope with
`least(4)`. A leased finishing step gets `Unproven` where the world holds links. Its size ground counts the
lease fence, the task put and one put per distinct handled event. Only a task serving a finding adds its scope
chain. An empty finish for a finding therefore reaches the bound's first refusal at 63 scopes. A finish for
another task can exceed the bound through its event puts alone: 62 events fit and 63 do not. Each distinct new
wait adds a wait put, and its selected completion adds an event put unless that event is already counted. A
registered wait adds no put. The window evaluates those choices against each snapshot it observes.
Every other verb gets no size ground. The kernel's bind binds at a chain of 60
scopes and answers `TooLarge` at 61, which the unit test
`a_bind_is_refused_by_size_from_the_chain_length_that_its_ground_names` reads beside the ground, and
`a_bind_is_refused_by_size_from_the_rows_its_walk_loads_where_the_chain_does_not_resolve` reads a bind of 60 rows
and one of 61 rows whose root names an absent parent. `a_finish_classes_a_size_refusal_by_the_size_window_of_its_slot`
reads the kernel's finish commit at 62 scopes and answer `TooLarge` at 63 beside the ground, and
`a_bind_and_a_dispatch_class_a_size_refusal_by_the_size_window_of_their_slot` reads a bind and a dispatch at 61.

**The judge.** `roles::windowed(error, size)` takes `TooLarge` as `Class::Refused` where the `Size` window is
absent or holds `refused`, and fails the run as `unclassified-error` with the error's text where the window
holds passing states alone. Every other error goes to `classify(error, false)`. The bind of `tasks::Host`,
the dispatch of `tasks::Run` and `roles::finish` class a `TooLarge` by it and count `bound.bind_too_large`,
`bound.mark_too_large` and `bound.finish_too_large` behind the judge through the helper `sized`, for each
`TooLarge` that it takes as a refusal; every other error of a finish goes to `finish_class` with the `Protected`
window. An answer beside no window is a refusal: with the oracle off, and for a row that the start snapshot
does not hold (a bind of an event or a dispatch or a finish of a task that the snapshot lacks). This was
weighed against failing a run on every `TooLarge` with the oracle off, under which one seed would pass with
the oracle on and fail with it off; so the judge judges where the gate reads, with the oracle on, and both
settings give one digest for a run that satisfies the checks. The three counters count in both settings,
so the witness counters agree as well.

**The sentences this entry changes.** In `27-the-role-core-s-error-classes-come-from-the-reference-kernel.md`:
"Every other value, `WrongTask`, `NotCorrelated`, `PayloadMissing`, `TooLarge`, `NotLeased`, `Unproven(_)`,
`Trace(_)`, `NotBuilt` and any value a later kernel adds to the `#[non_exhaustive]` enum, takes the wildcard
arm." `TooLarge` of a bind, a dispatch and a finish now passes the judge `windowed` ahead of `classify`; in every
other verb it keeps the wildcard arm. In `28-the-oracle-switch-and-the-cost-of-a-snapshot.md`, the exception that
`425-a-finish-s-refused-protected-check-is-a-refusal-only-beside.md` states for a refused protected check holds
for `TooLarge` as well: with the oracle off such an answer is a refusal, and with the oracle on it is an
unclassified error where every state inside the call passed its ground. The doc comment of `report::Oracle` keeps
its text, and this entry states the exception. In
`425-a-finish-s-refused-protected-check-is-a-refusal-only-beside.md`, the paragraph "The window" describes the
`Protected` stage of this form, and a finishing step now opens its windows with the oracle on in every world: in
a world with no links it holds its `Size` window alone. The doc comment of `roles::Class` names the class of
`TooLarge` beside the class of a refused protected check.

**Why `Ground` and `grounds` stand in `slot.rs`.** They stand beside `protected` of
`425-a-finish-s-refused-protected-check-is-a-refusal-only-beside.md` and `chain` of
`424-an-operator-slot-moves-scope-rows-and-the-call-rule-admitted.md`, which they call, since no predicate of the
core reads the length of a scope chain and the kernel's own walk is the code under judgment.

**The moved test.** `engine::tests::the_window_of_a_finishing_step_holds_the_check_at_each_state_inside_the_call`
reads `ctx.window(Stage::Protected)` where it read `ctx.window()`, and its first expectation, the windows of a
fixture with one link, keeps its text. Its second, for a fixture with no link, was one window, `None`; it is now
the windows of the stages `Protected` and `Size`: `None`, and `passed` true with `refused` false. It moves in the
window's commit, since that commit changes the signature it calls. The new test
`a_bind_and_a_dispatch_open_the_windows_of_their_grounds` reads the `Size` window of a bind and of a dispatch
through the engine, where an absent window would make every size refusal of a bind and a mark a refusal.

**The case.** `scenarios::authority::I4_SPAN` stands between the first and the second case of `sim::i4` in
`cases()`. `laddered(case, ladders, operator, seed, oracle)` builds the scenario of `I4_SHAPE`, sets the fixture's
ladders, takes the shape's own operator slot out and puts the given operator in as slot 0, so the liveness phase
restores a hung row ahead of every other slot's step; the case calls it with `LADDERS` and `Operator::on_span()`,
and its fixture holds no link. While the source's scope alone hangs, a bind, a mark and a finish commit; behind a
span the kernel answers them `TooLarge`, the role takes it as a refusal beside that state and holds the attempt
until the state changes, and behind the operator's restores the verb commits.

**Regression seeds.** Seed 209 fails the case as `unclassified-error` with the finish's second read behind a size
refusal made and its answer left unused (g068), left out (g069), or with the refusal standing where either read
holds (c629w); seed 121 fails it as `liveness-bound` with a mark over the bound planning again or answering
`Contended` whether or not its rows held (c365w). Each is the first failing seed of seeds 0 to 1,023 of the case
under its planted change, and before these lines each of the four planted changes passed every line of the list.
By the lead's ruling for this cycle a tried row red in that walk takes a line at its first failing seed, so
c365w's line stands beside the line of g068 that the ticket names. The other planted rows fail first at seeds the
list holds: 0, 1, 8 and 11. Seed 134 covers a separate bind regression: when the kernel skips its second read
of the rows of an oversized bind, the case fails as `unclassified-error`. The unchanged kernel passes all three seeds.

**What the build of the ticket leaves out, and why.** The independent build's judge of a denied send waits with
the unit that cuts a window at the call's last new read: no worded row fails by it at this head, and
`Denied(Publish)` stays a refusal by `classify`. The key of a `Get` and the walk's counters wait with that unit's
record of a call's reads, so no test of `ports.rs` moves. `Operator::on_ladders` differed from `on_span` by a count
of spans at none, and the test of one-row moves sets that count on a span operator. The operator's detour with
its case and the walk case wait with later units. The window that opens on the last judged snapshot waits with
the judges of a call's answer, so the engine builds one snapshot of its own at each bind, dispatch and finishing
step. The three regression seeds above come from runs of this case.

**Coverage limits.** The tests compare a non-finding finish that handles events against the kernel at 64 and
65 entries. The listed span case uses an empty finish; it does not exercise the wait-bearing finish. A continuing
step and a park over the transaction bound have no size window and keep the wildcard arm.

**The run's cap.** Over seeds 0 to 1,023 of the case with the oracle on and the unchanged kernel, the largest
count of port calls of one run is 979, 872 in the fault phase and 107 in the liveness phase, at seed 647, against
the run's cap of 1,200 port calls, a margin of 221. The figure is a sample of those 1,024 seeds and bounds no
other seed.

**Doc comments the comment check refused.** Each was refused three times by the worker's comment check in round 1
of the review, so it stands at its base wording or is left out, and this entry says what it would have said. The
doc of `slot::Ground` holds no sentence on `Walk`, which the paragraph "The window's general form" states. The doc of
`slot::grounds` keeps its base wording: the paragraph "The grounds" states each verb's ground and its count.
`KIND_OPERATE` keeps its base wording: the ordinals of `climb` stand in the paragraph "The operator on ladders".
`MOVES` keeps its base wording: `Operator::on_span` sets the budgets of `2 * MOVES` hangs while a bind or a send is
open, `MOVES` hangs while none is open and a task runs, and `MOVES` spans.
