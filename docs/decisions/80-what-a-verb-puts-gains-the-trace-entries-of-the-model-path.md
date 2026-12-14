# What a verb puts gains the trace entries of the model path
Area: Kernel verbs

This entry adds to "What a verb puts: notes, trace entries and the spend row, and no Scope" (the file
`79-what-a-verb-puts-notes-trace-entries-and-the-spend-row-and-n.md`), which the first of the runner's units U4,
U5 and U6 to land writes and each later one adds its kinds to.

`begin_run` puts one `TraceEntry`, the checkpoint, and `model_call` puts up to three a turn (the input, the
request and the output or the fault) beside the two spend commits of `reserve_spend` and `settle_spend`, and,
at a budget refusal, the alert's `Note`. Neither puts a `Scope`.

The case `p6::no_verb_puts_a_scope` and `p6::intake_facts_stand_on_the_task_record` run the function that calls
every verb, which now calls `begin_run` and `model_call` on their success paths, and the allowed set gains
`TraceEntry`. A model turn's hold needs room under the cap, and the fixture's cap of one billionth has none, so
each of the two callers raises the cap of the rig's scope before the function runs, by a fixture commit through
the observer handle. The hooked store's commit record sees the kernel's commits alone, so no recorded transaction
puts a `Scope`, and the rule that no verb puts one stands as the case observes it.
