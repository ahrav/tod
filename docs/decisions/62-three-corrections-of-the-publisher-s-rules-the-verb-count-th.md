# Three corrections of the publisher's rules: the verb count, the state-only answer and the order of `dispatch`'s answers
Area: Tasks, ledger and gate

This entry corrects three statements of "The publisher's rules: one write across holders, `Unknown` as a state,
and `reconcile_task`", the file `61-the-publisher-s-rules-one-write-across-holders-unknown-as-a.md`, which keeps
the bytes it landed with. A review round over that entry found its order of `dispatch`'s answers at odds with
the kernel's code and with two entries of ticket 11, "A send mark takes three store versions of its operation"
and "`dispatch` answers from an operation's state only while its task stands unchanged". The entry puts
`OutOfRange` ahead of the operation's state and names no version rule behind the publish check; the code and
those two entries give the state-only answer at every version and budget the versions where a commit takes
them. The round also found that the entry adds the verb `reconcile_task` and states no new count of verbs.
Every other line of that entry stands.

**The verb count.** With `reconcile_task` the kernel holds twenty verbs, seventeen of them with bodies, which
amends the count of "Lease renewal, the work queue, the wake context and a cancel that reaches the task tree":
nineteen verbs, sixteen of them with bodies.

**The state-only answer.** One sentence joins that entry's paragraph on `Unknown` as a state, behind the
sentence that the key absorbs a late `deliver`: a state-only answer, `OutcomeUnknown` included, needs no version
budget and holds at the largest version.

**The order of `dispatch`'s answers.** The sentence below replaces the first sentence of that entry's paragraph
on the order, the one that ends with "the outcome commit"; the sentences behind it stand. `dispatch` keeps its
body and answers in this order: `NotFound` for an absent task; `TaskCancelled`; the fence (`NotLeased`,
`LeaseLost`); `NotFound` for an absent operation; `WrongTask`; the state-only answer, which holds only while the
task's version stands, where `Unknown` gives `OutcomeUnknown` and `Confirmed` and `Failed` return the state;
`Denied(Publish)` from the publish check, where a denial and the lookup of a send again rest on rows whose
versions held when read again, and a granted first send rests its grant on the mark's version checks of the
task, each scope of the chain and the operation; for a send again, the lookup, where a held write's confirmation
takes one store version and answers `OutOfRange` at the largest; `OutOfRange` for a send with fewer than three
store versions left; `PayloadMissing`; the mark, the send and the outcome commit.
