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
  reconcile or a receipt confirms it.
- **The answer.** `dispatch` maps both to `Denied(Publish)`, in either order where both hold, only after the rows
  the mark read are read again with their versions unchanged, as the block did before; nothing is written, looked
  up or sent. A held task's `Confirmed` operation still answers `Confirmed` from its state.
- **What tests no fact.** `reconcile`, `reconcile_task` and `record_receipt` test no fact, and `request_effect`
  judges no authority, so it stays admitted for a held task. A parker's lease still dispatches an intent of its
  `Waiting` or woken task.

A held task is one that carries both facts; a task with one fact or none is clean, which is what the two controls of
the sealed send case show. The facts are judged at the mark alone: a private read committed after the mark's
commit does not stop that send. A denied action therefore passes no dispatch mark, and the defer is the build
plan's third gate outcome in the form this increment can give it, since no approval verb exists.
