# The denial read names a pause
Area: Tasks, ledger and gate

Since ticket 70 the dispatch mark answers `Denied(DenialKind::Publish)` for an operation past its checks of step 1
below while the store's own scope or a scope of the task's chain holds a pause time, and `Kernel::publish_denial`
read no pause: under such a pause, for a task that is not held and whose resolved chain grants the destination, it
answered `Ok(None)`. Ticket 186 gives the read the pause. This entry extends "A denied publish is explained by one
read beside the unchanged error" (`138-a-denied-publish-is-explained-by-one-read-beside-the-unchang.md`) by the
further cause that its entry "A further cause" foresees: one appended variant of `Denial`, its branch in the read
and one row of the case N2. It widens two entries of ticket 70 to the read. "bind and the dispatch mark honor the
store's pause" (`70-bind-and-the-dispatch-mark-honor-the-store-s-pause.md`) says "No other verb reads a pause";
that sentence no longer holds of `publish_denial`, which reads the pause and writes nothing. "The store's own scope
is the last scope id" (`70-the-store-s-own-scope-is-the-last-scope-id.md`) says that `bind` and the mark read a row
at the store's key whose fields other than `created_at` and `paused_at` differ from `Scope::store` as
`Unavailable`; that sentence now holds of the read too, for a task that is not held.

- **The variant.** `Denial::Paused { scope: ScopeId }` stands last, behind `Chain`. `scope` is the id of a scope
  whose record holds a pause time: `ScopeId::STORE` where the store's scope holds one, and otherwise the first
  scope of the task's resolved chain that holds one, walking from the task's own scope toward the root. The read
  holds the id at no further read: the store's id is a constant, and a chain scope's id stands in a row the walk
  loaded. A host can then say what is paused, and tell an operator's stop of the whole store from the pause of one
  area of work. A variant with no field was weighed and set aside: a host would then read the store's scope and
  the chain again to say what is paused. The name states what the kernel found.
- **The order of the answers.** One pass inside the kernel's attempt loop answers in this order, beside the order
  in which the dispatch mark judges the same rows:
  1. The task's row. An absent row is `NotFound` with the task's key, as before. The read judges no state, lease
     or operation, where the mark judges the cancelled task, the fence and the operation with its task and its
     settled states.
  2. A task whose row holds both `exposed` and `read_private` answers `Denial::Hold`, and the pass reads no scope
     row. The mark has no such step.
  3. `load_store_scope`, one `get` of the store's scope, the call and the answer of the mark: a row at the store's
     key whose fields other than `created_at` and `paused_at` differ from the store's own record is `Unavailable`.
  4. `judged_chain`, the call of the mark, which walks the chain and records the store's row and each scope row
     the walk loaded with its version, an absent one as absent.
  5. A pause time on the store's scope answers `Denial::Paused` with `ScopeId::STORE`, whether the chain resolves
     or not. The mark hands the chain to the admission as none.
  6. A walk that returns no chain answers `Denial::Chain`, as before, and the admission of the mark blocks. A pause
     time on a scope the walk loaded before it stopped counts for nothing in either.
  7. A pause time on a scope of the resolved chain answers `Denial::Paused` with the first such scope in chain
     order. The mark hands the chain to the admission as none.
  8. The publish rule answers, as before: `Denial::Publish` or nothing. The admission of the mark blocks where a
     scope lacks the destination, then defers a held task.
  9. The answer of steps 2 and 5 to 8 stands where every row the pass read still holds its version: the task's
     row, the store's scope (an absent one as absent) and each scope row. Otherwise the pass runs again, and after
     the kernel's attempt bound the answer is `Contended`, as before. The mark answers `Denied(Publish)` for a
     block and for a defer on the same confirmation.

  `NotFound` and `Unavailable` are answered from the read that met them, as `dispatch` answers them. The read
  still takes no lease, judges no task state, commits nothing, calls no port but the record store's `get` and
  never returns `Denied`, and no verb takes its answer as an input.
- **The hold under a pause.** For a task whose row holds both `exposed` and `read_private` while the store or a
  scope of its chain is paused, the read answers `Denial::Hold` and reads no scope row. The hold is the task's own
  and no resume lifts it, so a paused scope's id would send the caller to wait for a resume after which the send
  is still denied. The mark meets the pause first: it hands a paused chain to the admission as none, which the
  admission blocks ahead of a defer. `dispatch` answers `Denied(Publish)` under either order for an operation past
  the mark's checks of step 1, so the two orders differ in the read's answer alone. Ticket 138's entry answers the
  hold ahead of the chain, and an assertion of N2 holds that a held task's read makes no `get` of a scope key of
  its chain, which a chain scope's pause answered first would break.
- **Behind the hold, the mark's order.** The store's pause, then a chain that does not resolve, then the first
  paused scope of the resolved chain, as `Denial::Publish` names the first scope that lacks the grant, then the
  publish rule. The store's pause stands ahead of a chain that does not resolve, as `bind` and the mark count the
  store's pause on such a chain. A pause stands ahead of the publish rule: under a pause no destination is
  admitted, so a list of allowed destinations would mislead, as ticket 138's entry says of the hold.
- **A row at the store's key in another shape.** For a task that is not held the read answers `Unavailable`, the
  answer of `bind` and the mark, by the function they call. A held task is answered ahead of the store's scope: the
  pass loads no scope row, the store's among them, and a pass that confirms keeps its 2 `get` calls. So over such a
  row the read answers `Denial::Hold` for a held task, and `dispatch` answers `Unavailable` for that task's
  operation once the mark is past its checks of step 1 and reaches `load_store_scope`.
  Loading the store's scope ahead of the hold was weighed: it answers `Unavailable` as the mark does and costs every
  held task's read one more row.
- **What the read costs.** For a task that is not held, a pass reads one row more than before: the store's scope,
  loaded once and confirmed once. Every row of a pass that confirms costs two `get` calls, one that loads it and
  one that confirms it. For a chain of n scopes that resolves, under no pause, one pass that confirms took n + 1
  rows by 2n + 2 `get` calls before this change and takes n + 2 rows by 2n + 4 calls with it. A held task's pass
  that confirms makes 2 calls before and after. The confirmation stops at the first row that moved, and the pass
  runs again, so one read makes at most the kernel's attempt bound of passes (step 9). Where the store is paused
  the pass still walks the chain, as the mark does.
- **The fourth cause of `Denial::Chain`.** Beside an absent or ill-formed scope and a walk that meets a scope
  twice, a walk that reaches the store's own id `ScopeId::STORE` resolves no chain: since ticket 70 `scope_chain`
  stops at that id before it loads the row. The doc of `Denial::Chain` names the four causes.
- **What the doc of the read leaves to this entry.** The doc of `publish_denial` states the order, what `Ok(None)`
  means, the retry of a pass whose rows moved and the `Contended` answer. The rows an answer stands on and the
  `Unavailable` answer for a row at the store's key in another shape are those of steps 3 and 9 above.
- **One judgment of the pause.** The read finds the paused scope over the same rows from which `judged_chain`
  computes the flag `paused` that `bind` and the mark take, and in a debug build an assertion checks, on every pass
  that walks the chain, that the two agree, so the read and the mark judge one pause.
- **What stays.** `dispatch`, `bind` and every other verb answer as before, and the ledger module is unchanged.
  `KernelError` and `DenialKind` keep their variants. `Denial::Hold`, `Denial::Publish` and `Denial::Chain` keep
  their shapes and, for a task under no pause whose store's row is absent or in the store's own shape, their
  answers. `load_store_scope` and `judged_chain` keep their bodies.
- **What waits.** The order of the hold against the chain and the pause in the read, beside the order of the gate's
  admission, which judges a block ahead of a defer, waits for the first increment that lets a grant lift a hold. A
  grant that lifts a pause, and any change of what `dispatch` answers, wait for a ticket that asks for one.
- **What a relay passes on.** OQ4 of the scopes specification covers the scope id of `Denial::Paused` as it covers
  that of `Denial::Publish`: the read is host-side, and what a relay passes on to a run stays the relay's ticket's
  decision.
- **The case.** N2, `acceptance::p6::denial_names_the_rule_and_what_is_allowed`, gains its sixth row, "the pause".
  `acceptance::p8::a_pause_changes_no_other_verb` names the read, for a task that is not held, as the third verb
  that reads the store's scope, and under each of its two pauses reads the denial of a new task of the root scope,
  with nothing written.
