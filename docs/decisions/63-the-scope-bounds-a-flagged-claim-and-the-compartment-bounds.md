# The scope bounds a flagged claim, and the compartment bounds a completion
Area: Tasks, ledger and gate

Decision 16 of the tasks, ledger and gate specification adds two bounds. It replaces the sentences on `read`,
`register_wait` and `settle_wait` in "The reference kernel's verb bodies" where they differ: an early completion
of `register_wait` also needs the event's compartment to be the wait's, which is the registering task's. It narrows "`bind` returns an optional
task id": its case of a correlated event bound to its wait's task now holds only where the event's compartment is
the wait's. It extends the entries
"Two refusals the integrity cases add to `dispatch` and `read`" and "The staged finish, a completion beside its
settled wait, and a handled mark that names its continuation".

**A flagged claim.** `read` denies, with `Denied(Read)`, a claim whose `untrusted_origin` is true, whose state is
other than `Verified` and whose `scope` differs from the actor's task's `scope`, compared by equality of the two
fields, on the requested row and on every row of a note's citation walk. Two projects may share one compartment,
so the scope decides and the compartment does not. The denial commits nothing and moves no version. The rule passes
the sealed pair of the integrity specification; the other readers and whether a served flagged claim exposes its
reader are the lead's, with the package that builds claims.

**A completion.** An event completes a wait only in the wait's compartment; a registration's wait stands in the
registering task's compartment.

- `bind` of a correlated event whose compartment differs from its wait's returns `Ok(None)` and commits nothing.
  An event that already names a task still returns that task.
- `settle_wait` with a completion answers in the order this ticket and the staged finish share: `NotRegistered`;
  `NotFound` for an absent event; `NotCorrelated` for another correlation id, then for an event whose compartment
  differs from the wait's, whatever the wait's state; `WrongTask`; then the wait's state. The doc comment of
  `NotCorrelated` names both causes, and its `Display` text stays.
- The matching helper, `completion_of`, passes over an event of another compartment, so a registration, a step's
  new wait, the further look and `next_work`'s offer never take it. That event stays `Pending` and keeps its
  stored binding, so an unbound one stays unbound, and intake health counts it.
