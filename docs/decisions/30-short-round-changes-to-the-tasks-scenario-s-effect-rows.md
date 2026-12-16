# Short round changes to the tasks scenario's effect rows
Area: Simulation rig

This entry amends the entries of ticket 30 that each paragraph below names. Where a paragraph names a rule of
one of them, it replaces that rule; the rest stands. The review panel's short round on the second review's
fixes found each point.

**A panic in the edited-value case.** This amends `30-replayable-acceptance-cases-and-receipt-witnesses.md`.
The case's body runs under a panic capture. A panic in the setup, in an edit or in an evaluation
returns a failed report of the case at its seed, with the failure id `panic` and the payload's text, so the
runner prints the failure text with both replay commands and the binary exits with status 1.
`engine::panic_text` consumes the caught payload: it returns a text payload's text and drops the payload, and
it leaks a payload other than text, as the engine's handler does, since its destructor could panic outside the
capture. `panic_text` is `pub(crate)` for this use.

**A planned-cancel operation in flight.** This amends `30-the-host-and-run-steps-of-the-tasks-scenario.md`,
whose sentence on row 4's witness is corrected in place. The run step's selection read the step's own snapshot
alone. A slot nested inside another slot's `dispatch` could send the same operation, lose the answer and leave
a write that the outer call's lookup confirmed ahead of the cancel, and no closing verb then reached row 4 for
that operation. The run roles of one scenario now share one set of operation ids, built with the scenario. A
`dispatch` of an operation whose task the plan cancels holds the id in the set from ahead of its fenced call
until the call returns, whatever the call answers, and the selection skips such an operation while the set
holds its id. The set adds no draw to a slot's stream, and both oracle settings read it alike. An operation
that stands `Dispatched` with no held write and no `dispatch` in flight stays a candidate.

**The way into the scenario's roles.** This amends the paragraph "The way into the scenario" of
`30-second-review-changes-to-the-tasks-scenario-s-effect-rows.md`. `Host::new` and the `plan` field of each
role are `pub(crate)`, and `Run::new` is private to `roles::tasks`. The roles index a plan's tasks by an ordinal
of its expected work and the expected work by an ordinal of its tasks, and a plan built by hand can hold the two
at different lengths. `Slot::all` builds every slot of a scenario, each with its `Host` and its `Run`, over one
sending set; `scenarios::tasks::scenario` calls it over a plan that `TaskPlan::new` drew, and the crate's own
unit tests build the roles too. Another crate names the two types and builds neither, which a doc test of each
type holds. The fields of `TaskPlan` stay public, since the plan tests of the graded file read them.

**The rows of an edit's failure text.** This amends the paragraph "The graded checks" of
`30-second-review-changes-to-the-tasks-scenario-s-effect-rows.md`, whose first sentences are corrected in place.
Each edit of the edited-value case names its function beside its clause: `i1_a` for `I1.a`, `commit_step` for
`I1.f`, `registration` for `I3.b`, `i6_c` for the label `I6.c, I6.d`, and the end condition's own name for an
end edit. A violation row stands at two spaces as `<function> <clause>: <state>`, and the check requires each
row to name the edit's pair. The rows differ from one another, so two copies of one `end_intake` row are one
row and fail the edit. A line at any other indent, and a line at two spaces that is no row and no decision
line, fail it too.

**A run with the oracle off judges nothing.** This amends the paragraph "The sweep's list" of
`30-second-review-changes-to-the-tasks-scenario-s-effect-rows.md`. The sweep compares the digest and the
witnesses of a case's two runs at the oracle seed and reads premises on the run with the oracle on alone, so a
case that ran with the oracle on in both modes passed it. The sweep's test now also requires that each case's
report at the oracle seed with the oracle off holds no premise and no accepted count, and a test holds that a
case which ignores its mode fails that check. The check stands in the graded file, since `sweep` is the
engine's.
