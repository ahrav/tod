# Allow, block and defer at the dispatch mark
Area: Tasks, ledger and gate

This entry extends "Two refusals the integrity cases add to `dispatch` and `read`", as decision 14 of the
specification of packages 3, 4 and 6 (#52) has it. One function of the gate, `admission`, takes the place of the
publish check in the dispatch mark: after the answers that come from the operation's state, and before the
lookup of a send again. It gives one of three outcomes.

- Block: the scope chain is absent, ill-formed or cyclic, or a scope of it lacks the destination in its publish
  set. The owner's commit that restores the grant lifts it.
- Defer: the task row that the mark fetched, whose version the mark's commit checks, holds both `exposed` and
  `read_private`. No grant lifts it in this increment: an intent stays `Intended`, the form in which it would
  wait for an approval, and a held `Dispatched` operation is neither looked up nor sent, and rests until a
  reconcile or a receipt confirms it.
- Allow: neither holds.

`dispatch` returns `Denied(Publish)` for a block and for a defer, in either order where both hold, for a first
send and for a send again, and only after the rows the mark read were read again with their versions unchanged,
as the block did before; nothing is written, looked up or sent. A held task's `Confirmed` operation still answers
`Confirmed` from its state. `reconcile`, `reconcile_task` and `record_receipt` test no fact, `request_effect`
judges no authority and stays admitted for a held task, and a parker's lease still dispatches an intent of its
`Waiting` or woken task. A denied action therefore passes no dispatch mark. The approval that releases a held
intent is later work.

The gate builds no approval and reads no check, so it holds no record that marks one as passed: no text of a
run, tool output, completion payload or event's bytes can lift a defer.
