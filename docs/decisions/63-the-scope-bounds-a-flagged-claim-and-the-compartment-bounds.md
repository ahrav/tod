# The scope bounds a flagged claim, and the compartment bounds a completion
Area: Tasks, ledger and gate

This entry extends "Two refusals the integrity cases add to `dispatch` and `read`" and replaces the sentences on
`bind`, `register_wait` and `settle_wait` of "The reference kernel's verb bodies" where they match a completion
by correlation id alone, as decision 16 of the specification of packages 3, 4 and 6 (#52) has it.

`read` denies, as `Denied(Read)`, a claim whose `untrusted_origin` is true, whose state is other than `Verified`
and whose `scope` differs from the `scope` of the actor's task row, by equality of the two fields, on the
requested row and on every row of a note's citation walk. Two projects may share one compartment, so the scope
decides. The rule passes the sealed pair of the integrity cases; which further readers a flagged claim is denied
to, and whether a served flagged claim exposes its reader, stay with the lead.

An event completes a wait only in the wait's compartment. `bind` of a correlated event whose compartment differs
from its wait's returns `Ok(None)` and commits nothing; an event that already names a task still returns it.
`settle_wait` answers, in order: `NotRegistered`; `NotFound` for an absent event; `NotCorrelated` for another
correlation id, then for an event whose compartment differs from the wait's; `WrongTask`; and then the wait's
state, so a foreign event answers `NotCorrelated` whatever the wait's state. The matching helper that pages a
correlation id's pending events passes over an event whose compartment differs from the wait's, which for a
registration is the registering task's, so `register_wait`, the further look after a park and `next_work` take
only a completion of the wait's compartment. The foreign event stays `Pending` and unbound, and intake health
counts it. The doc comment of `NotCorrelated` names both causes; its `Display` text stays.

The goal that a call acts under is the scope chain, read inside each admitting call. No kernel verb puts a
`Scope`, and no goal file is loaded.
