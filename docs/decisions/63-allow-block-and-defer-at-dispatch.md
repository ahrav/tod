# Allow, block and defer at `dispatch`
Area: Tasks, ledger and gate

Decision 14 of the tasks, ledger and gate specification puts one function of the gate, `admission` in
`gate/mod.rs`, where the publish check of the dispatch mark stood. It replaces the sentence of "The reference
kernel's verb bodies" that `dispatch` checks the publish set of the task's effective authority, and it extends
"Two refusals the integrity cases add to `dispatch` and `read`", whose first bullet it builds.

- **Where it stands.** After the answers that come from the operation's state (`Unknown`, `Confirmed`, `Failed`)
  and before the lookup of a send again, for a first send and for a send again alike.
- **Block.** A scope of the chain lacks the destination in its publish set, or the chain is absent, ill-formed or
  cyclic. A block lifts with the owner's commit that restores the grant.
- **Defer.** The task row fetched at the mark holds both `exposed` and `read_private`. The mark's commit checks that
  row's version, so a fact committed between the admission and the mark fails the mark, and the next plan defers.
  No grant lifts a defer: an intent stays `Intended`, the form in which it would wait for an approval that a later
  package builds, and a held task's `Dispatched` operation is neither looked up nor sent, and rests until a
  reconcile or a receipt confirms it. Where no send is outstanding, the destination holds no write and no valid
  receipt arrives, such an operation stays `Dispatched`: the task's finish is refused at the Evidence stage, and
  the task ends only by a cancel in this increment. A cancel ends the task and leaves the operation as stored, so
  a late receipt or a lookup that finds the write still confirms it. How a later approval releases a held
  `Dispatched` row, beside a held intent, is the specification's OQ3.
- **The answer.** `dispatch` maps both to `Denied(Publish)`, in either order where both hold, only after the rows
  the mark read are read again with their versions unchanged, as the block did before; the attempt that answers
  writes, looks up and sends nothing. An earlier attempt of the same call may have admitted a `Dispatched` send,
  looked its write up and then failed its mark on a fact committed after that lookup, so the call's destination
  log can hold that lookup; the call sends nothing. The specification's words promise no lookup for the denied
  call; this entry reads that promise for the attempt that answers, by the lead's ruling, because a lookup
  changes nothing at the destination and the earlier attempt looked up while the chain and the facts still
  admitted the send. A hold that lands between the recheck and the lookup inside one call is met by that call's
  lookup, which changes nothing at the destination: a write it finds confirms the operation, as a reconcile does,
  and with none found the mark of that attempt conflicts on the task row, so the call sends nothing. A held task's
  `Confirmed` operation still answers `Confirmed`
  from its state.
- **What tests no fact.** `reconcile`, `reconcile_task` and `record_receipt` test no fact, and `request_effect`
  judges no authority, so it stays admitted for a held task. A parker's lease still dispatches an intent of its
  `Waiting` or woken task.

A held task is one that carries both facts; a task with one fact or none is clean, which is what the two controls of
the sealed send case show. The facts are judged at the mark alone: a private read committed after the mark's
commit does not stop that send. A denied action therefore passes no dispatch mark, and the defer is the build
plan's third gate outcome in the form this increment can give it, since no approval verb exists.
