# bind and the dispatch mark honor the store's pause
Area: Kernel verbs

A scope chain is paused while the store's scope holds a time or a scope of the resolved chain holds one. `bind`
reads a pause only where it would create a task, for an event with no task and no correlation id: one `get` of the
store's scope, then the walk of the event's chain, through the gate module's `judged_chain`, which takes the store's
row as its caller read it and collects each row with its version, or as absent. Both reads stand before the mint and
before the store's time is read, so a paused `bind` returns no task, draws nothing from the entropy port and writes
nothing, and the event stays `Pending` and unbound. Otherwise its one commit holds the two puts, a check of each row
the walk read (`Absent` for a row read absent) and a check of the store's scope. A pause that lands between the
reads and the commit fails the commit, and the next plan returns no task. For a chain the walk cannot resolve only
the store's pause counts: a time on a scope the walk loaded before it stopped pauses nothing, and the event binds as
it did before this change. `bind` judges from the rows it read with no second pass, so a chain re-parented during
the walk can read as paused once; the event then stays unbound.

The dispatch mark reads the store's scope before the chain through the same helper, onto the rows that its check of
unchanged rows covers, and the gate's admission takes the pause as one more input that blocks. So a paused chain
answers `Denied(Publish)` before any lookup, commit or destination call, for a first send and a send again, with the
operation unchanged; a mark that committed before a pause still makes its one delivery. Otherwise the mark's commit
adds the check of the store's scope. The answers that come before the admission (a cancelled task, the fence, a
settled operation) keep their order. This adds to "Allow, block and defer at `dispatch`" and to "The reference
kernel's verb bodies".

A failed read of the store's scope inside either verb is `Unavailable` with nothing written. No other verb reads a
pause: intake, claims, steps, waits, effect requests, receipts, `reconcile`, `cancel_task` and `read` run as before,
and an event that names a task and a completion that binds to its wait's task read none. Each verb checks one row
for each scope of a chain and one more, so the mark refuses a chain deeper than 60 scopes as too large, and `bind`
one deeper than 61.
