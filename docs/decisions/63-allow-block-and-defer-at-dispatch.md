# Allow, block and defer at `dispatch`
Area: Tasks, ledger and gate

Decision 14 of the tasks, ledger and gate specification puts one function of the gate, `admission` in
`gate/mod.rs`, where the publish check of the dispatch mark stood. It replaces the sentence of "The reference
kernel's verb bodies" that `dispatch` checks the publish set of the task's effective authority, and it extends
"Two refusals the integrity cases add to `dispatch` and `read`", whose first bullet it builds. What it changes for a
send again of "The reference kernel's verb bodies" stands in "A send again raced behind its lookup answers
`Contended`".

- **Where it stands.** After the answers that come from the operation's state (`Unknown`, `Confirmed`, `Failed`)
  and before the lookup of a send again, for a first send and for a send again alike.
- **Block.** A scope of the chain lacks the destination in its publish set, or the chain is absent, ill-formed or
  cyclic. A block lifts with the owner's commit that restores the grant.
- **Defer.** The task row fetched at the mark holds both `exposed` and `read_private`. The mark's commit checks that
  row's version, so a fact committed between the admission and the mark fails the mark. A first send then plans
  again and defers; a send again, whose mark commits after its lookup, answers `Contended`, and the caller's next
  `dispatch` defers.
  No grant lifts a defer: an intent stays `Intended`, the form in which it would wait for an approval that a later
  package builds, and a held task's `Dispatched` operation is neither looked up nor sent, and rests until a
  reconcile or a receipt confirms it. Where no send is outstanding, the destination holds no write and no valid
  receipt arrives, such an operation stays `Dispatched`: the task's finish is refused at the Evidence stage, and
  the task ends only by a cancel in this increment. A cancel ends the task and leaves the operation as stored, so
  a late receipt or a lookup that finds the write still confirms it. How a later approval releases a held
  `Dispatched` row, beside a held intent, is the specification's OQ3.
- **The answer.** `dispatch` maps both to `Denied(Publish)`, in either order where both hold, only after the rows
  the mark read are read again with their versions unchanged, as the block did before. The specification's
  promise holds for the whole call: a call that answers `Denied(Publish)` has written, looked up and sent
  nothing. The code keeps it by the order of the mark and by one rule on its commit. The admission and the recheck
  of the rows come before the lookup of a send again, and a send again commits its mark inside the attempt that
  made the lookup: a conflict of that commit answers `Contended`, whatever row moved, so the attempt that looked
  up is the call's last. A conflict ahead of any lookup, a first send's mark or a row that moved before the
  recheck, plans again as every verb does. The caller's next `dispatch` reads the rows anew: where a fact or a
  revoke landed it answers the denial with no call at the destination, and where the chain still grants it looks
  the write up and sends, or confirms a write it finds. A hold that lands between the recheck and the lookup
  inside one call is met by that call's lookup, which changes nothing at the destination: a write it finds
  confirms the operation, as a reconcile does, and with none found the mark conflicts on the task row and the
  call answers `Contended` with nothing sent. `private_read_during_a_mark_holds_the_send` holds the raced send
  again's `Contended` with its one lookup and the next call's denial with no destination call, and its control
  holds `Contended` behind a lookup with both facts as they stood, then the next call's one delivery. A held
  task's `Confirmed` operation still answers `Confirmed` from its state.
- **What tests no fact.** `reconcile`, `reconcile_task` and `record_receipt` test no fact, and `request_effect`
  judges no authority, so it stays admitted for a held task. A parker's lease still dispatches an intent of its
  `Waiting` or woken task.

A held task is one that carries both facts; a task with one fact or none is clean, which is what the two controls of
the sealed send case show. The facts are judged at the mark alone: a private read committed after the mark's
commit does not stop that send. A denied action therefore passes no dispatch mark, and the defer is the build
plan's third gate outcome in the form this increment can give it, since no approval verb exists.
