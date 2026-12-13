# What a verb puts: notes, trace entries and the spend row, and no Scope
Area: Kernel verbs

The specification of tasks, the ledger and the gate (issue 52) holds the record G-5 and its case
`p6::no_verb_puts_a_scope`: a run's verbs change no scope. Read narrowly, the case's list of the kinds a verb
puts (`Task`, `Event`, `Wait`, `Operation`, `SourceCursor`) is the whole set. This entry takes the wider reading:
the kernel's verbs also put notes (`raise_alerts` and a budget refusal's alert), trace entries (the trace verbs)
and the spend row (`reserve_spend` and `settle_spend`), and no verb puts a `Scope`. A scope's fields, its cap among
them, change by the owner's commit alone, and a lowered cap reaches a reservation in flight through the scope
row's store version, which the reservation's commit checks.

The case runs every verb of the rig's kernel and checks each put's kind against its allowed set; this ticket adds
`reserve_spend` and `settle_spend` to the function that runs every verb (a reservation of zero, settled at zero)
and `Spend` to the allowed set. The first of the runner's units U4, U5 and U6 to land writes this entry, and each
later one adds its kinds to it.
