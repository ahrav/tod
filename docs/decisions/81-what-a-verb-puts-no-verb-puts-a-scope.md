# What a verb puts: no verb puts a `Scope`
Area: Kernel verbs

Record G-5 of the tasks, ledger and gate specification says the verbs put tasks, events, waits, operations and
source cursors alone, and its case `p6::no_verb_puts_a_scope` expected `run_tool` and `ask_person` to refuse.
This entry gives the wider reading that package 5 needs: the verbs also put notes, trace entries and the spend
row, and no verb puts a `Scope`. It adds to ticket 79's entry on that reading (the file
`79-what-a-verb-puts-notes-trace-entries-and-the-spend-row-and-n.md`), which the first of units U4, U5 and U6
to land writes and each later one adds its kinds to, as ticket 80's entry does for unit U5 (the file
`80-what-a-verb-puts-gains-the-trace-entries-of-the-model-path.md`). Unit U6 adds `Note`: the tool-call note of
`run_tool` and the question note of `ask_person`. The case `no_verb_puts_a_scope` runs both verbs on their
success path, calls `jobs` and `job_log`, and counts `Note` among the kinds that `model_call`, `run_tool` and
`ask_person` may put: its sweep groups the commits by verb, requires a note of each of `run_tool` and
`ask_person`, and fails a note in the commit of a verb whose rows of the table `VERB_PUTS` of
`crates/tod-kernel/tests/acceptance_p6.rs` hold no `Note`; `model_call` holds a `Note` row of ticket 80 for the
budget alert's note, which the sweep's `model_call` puts at its refusal under the cap of one billionth. Its
sweep calls `dispatch` before `run_tool` exposes the task and keeps every read in the task's compartment, so
the clean task's sends stay admitted, and it takes in an arrival for the tool call's id and for the question's
id, so the two waits the verbs open are settled before the case goes on.
