# What a verb puts gains the trace entries of the model path
Area: Kernel verbs

This entry adds to "What a verb puts: notes, trace entries and the spend row, and no Scope" (the file
`79-what-a-verb-puts-notes-trace-entries-and-the-spend-row-and-n.md`), which the first of the runner's units U4,
U5 and U6 to land writes and each later one adds its kinds to.

`begin_run` puts one `TraceEntry`, the checkpoint, and `model_call` puts up to three a turn (the input, the
request and one terminal entry: the output, the fault or the late output) beside the two spend commits of
`reserve_spend` and `settle_spend`, and, at a budget refusal, the alert's `Note`. Neither puts a `Scope`.

The cases `p6::no_verb_puts_a_scope` and `p6::intake_facts_stand_on_the_task_record` run the function that calls
every verb, which now calls `begin_run` and `model_call`. The kinds a commit may put are allowed by verb, in the
table `VERB_PUTS` of `crates/tod-kernel/tests/acceptance_p6.rs`: beside the kinds every verb may put (`Task`,
`Event`, `Wait`, `Operation`, `SourceCursor`), a commit may put one row of each kind the table gives its verb:
`Spend` for `reserve_spend` and for `settle_spend`, the rows of ticket 79, `TraceEntry` for `begin_run`, and
`Spend`, `TraceEntry` and `Note` for `model_call`. No row of the table holds `Scope`. The entry of ticket 79 says
that the case reaches no budget refusal's note and that its allowed set holds no `Note` and no `TraceEntry`;
with this ticket the sweep reaches that note through `model_call`, and the table holds the two kinds for this
ticket's two verbs alone.

Both cases keep the fixture's cap of one billionth, under which they ran before this ticket. A model turn's hold
needs room under the cap, and that cap has none: in the sweep `begin_run` stores its checkpoint in one commit,
and `model_call` answers `Denied(Budget)`, sends nothing and commits once, a put of the budget alert's `Note`.
It is the one refusal of the sweep that commits. The sweep holds it to that write: the note stands at the id
derived from the scope row's store version, every other row keeps its store version, the alert's text is the one
blob put and the destination's log is unchanged.

The turn's success path runs in a case of its own, `p6::a_funded_model_turn_puts_no_scope`. Its fixture commits a
cap of 2^40 billionths before the case arms the commit record. The case runs `begin_run` and `model_call` for a
clean task and for a task that holds both facts: each turn is answered, sends once and keeps the task's facts,
each `begin_run` commits one `TraceEntry`, and each turn commits five times, by kind a `Spend`, three times a
`TraceEntry` and a `Spend`: the turn's hold, input, request, output and settle. The recorded commits pass the
same table, and none puts a `Scope`.

The commit record sees the commits of the kernel's handle alone, and a fixture commits through the observer
handle. So each of the three cases also reads every scope row with its store version through the observer
handle, at the arming of the commit record that judges these kinds and after the last commit that record
judges, and requires the two reads equal: no handle puts a scope row inside a window that the record judges,
and the rule that no verb puts a `Scope` stands as the cases observe it.
