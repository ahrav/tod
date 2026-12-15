# What a verb puts: no verb puts a `Scope`
Area: Kernel verbs

Record G-5 of the tasks, ledger and gate specification says the verbs put tasks, events, waits, operations and
source cursors alone, and its case `p6::no_verb_puts_a_scope` expected `run_tool` and `ask_person` to refuse.
This entry gives the wider reading that package 5 needs: the verbs also put notes, trace entries and the spend
row, and no verb puts a `Scope`. The first of units U4, U5 and U6 to land writes this entry, and each later one
adds its kind here. Unit U6 adds `Note`: the tool-call note of `run_tool` and the question note of `ask_person`.
The case `no_verb_puts_a_scope` runs both verbs on their success path, calls `jobs` and `job_log`, and counts
`Note` among the kinds that `run_tool` and `ask_person` alone put: its sweep groups the commits by verb, requires
a note of each of the two and fails a note in another verb's commit. Its sweep calls `dispatch` before `run_tool`
exposes the task and keeps every read in the task's compartment, so the clean task's sends stay admitted, and it
takes in an arrival for the tool call's id and for the question's id, so the two waits the verbs open are settled
before the case goes on.
