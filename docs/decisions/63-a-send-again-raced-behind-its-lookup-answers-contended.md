# A send again raced behind its lookup answers `Contended`
Area: Kernel verbs

This entry changes what three landed entries say of a send again of `dispatch`, and each of them keeps its bytes.
"The reference kernel's verb bodies" (`11-the-reference-kernel-s-verb-bodies.md`) says that a commit that returns
`Conflict` plans its transaction again from fresh reads, up to eight plans. "A send mark takes three store
versions of its operation" (`11-a-send-mark-takes-three-store-versions-of-its-operation.md`) says that a takeover
between the plan and the mark fails the mark's check on the task's version, that the next plan's fence returns
`LeaseLost`, and that the commits return `Contended` after eight plans. The entry
`57-lease-renewal-the-work-queue-the-wake-context-and-a-cancel-t.md`, "Lease renewal, the work queue, the wake
context and a cancel that reaches the task tree", says that a verb whose commit still guards the task version a
renewal moved plans again from fresh reads, repeating its reads and any destination lookup, and can end
`Contended` after its attempts. For a send again whose lookup finds no write, each of those sentences now holds up
to the lookup and no further: a takeover, a cancel or a renewal that commits between that lookup and the mark's
commit makes the mark conflict, and that `dispatch` answers `Contended` in the same attempt, with no second plan
and no second lookup. The caller's next `dispatch` reads the rows anew, and its fence and state checks give the
answer the stored rows hold, `LeaseLost` or `TaskCancelled` among them. The verb bodies' sentence that a denial
and a lookup rest on rows that held together at one instant stands for the rows: before a denial and before a
lookup the mark reads the task, the operation and each scope of the chain again, and a changed version starts the
plan over.

What changes is the call whose mark meets a conflict after its lookup. Under the verb bodies' rule that call
planned again, and where a revoke or a fact had landed under the mark, the next plan answered `Denied(Publish)`,
so a denied call's destination log could hold one lookup. The rule keeps every other transaction. A send again now
commits its mark inside the attempt that made the lookup, and a conflict of that commit answers `Contended`,
whatever row moved. The raced call writes and sends nothing, and its one destination call is the lookup. The
denial comes from the caller's next `dispatch`, which reads the rows anew and answers `Denied(Publish)` with no
call at the destination; where the chain still grants, that next call looks the write up and sends it, or confirms
a write it finds. A conflict ahead of any lookup, a first send's mark among them, plans again as before.

The reason is the specification's sentence (issue 52, decision 14) that `dispatch` maps a block and a defer to
`Denied(Publish)` "with nothing written, looked up or sent, for a first send and for a send again". With this
change the sentence holds for the whole call. The decision panel's ruling `ask:pr134-denied-dispatch-lookup`
named the change. The case `acceptance::p6::private_read_during_a_mark_holds_the_send` holds the raced send
again's `Contended` and the next call's denial, and its control holds `Contended` behind a lookup with both facts
as they stood and the next call's one delivery.
