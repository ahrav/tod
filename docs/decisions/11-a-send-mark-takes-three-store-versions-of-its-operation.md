# A send mark takes three store versions of its operation
Area: Kernel verbs

This entry extends the bullet on `dispatch` in "The reference kernel's verb bodies" and replaces its first
sentence, which refused every operation with fewer than two store versions left, ahead of the state match. The
decision panel held a review finding on that budget: an outcome of `Unknown` takes the second version, and the
receipt or the lookup that settles it needs a third, so at the version ceiling an accepted write stayed `Unknown`
for good, against invariant 2's sentence that a late receipt settles the operation. The same check refused a
replay of `Confirmed` or `Failed`, an `OutcomeUnknown` answer and a held write's confirmation near the ceiling,
though none of them sends.

`dispatch` budgets the versions where its commits take them:

- A send mark, a first send's and a send again's alike, needs three versions left on the operation's row: one
  for the mark, one for the outcome, and one for the receipt or the lookup that settles an `Unknown` outcome.
  With fewer, `dispatch` returns `OutOfRange` before the mark and the send, so nothing is sent or written. At
  three below the largest version a send is admitted; at two below it is refused.
- The confirmation of a held write that the lookup of a send again finds takes one version; at the largest
  version it is refused with `OutOfRange`, and nothing is sent or written.
- A state-only answer writes nothing and takes none: `Confirmed` and `Failed` return the state and `Unknown`
  returns `OutcomeUnknown` at every version.

A replacement of an `Intended` operation's payload, through `request_effect` or a continuing `commit_step`, takes
one version ahead of the three its send needs. Where the row's version leaves no room for the four, the verb
returns `OutOfRange` before it stores the new payload, and the row keeps its payload: at four below the largest
version a replacement is accepted and sent; at three below it is refused, and a later `dispatch` sends the bytes
the row held. `plan_effect` and the mark read the three from one constant. Each send attempt takes one version, so
a send again after an `Unavailable` destination spends one of the row's remaining versions; a row near the
ceiling can end `Dispatched` with fewer than three left and need a cancel of its task.

The budget reserves the versions of the call's own commits. The three-version check keeps every other send of
the kernel's verbs off a row whose pending send holds those versions, so only a commit made outside the kernel's
verbs takes one of them between the mark and the settlement; a settlement put under the largest version then
meets `Conflict` on each attempt and the call ends in `Contended`, as the store's contract has every put under
`Version(u64::MAX)` conflict.

The order of `dispatch`'s refusals as the reference kernel has it replaces the one in "Three behaviors of the
reference kernel's own choice": `NotFound` for the task; `TaskCancelled`, before the fence is consulted;
`LeaseLost` from the fence, or `NotLeased` for a matching token on a task no claim granted; `NotFound` for the
operation; `WrongTask`; on `Unknown`, `Confirmed` or `Failed` the state-only answer (`OutcomeUnknown` on
`Unknown`), once the task's version stands across its two reads; `Denied(Publish)`; on `Dispatched` the lookup,
whose held write is confirmed or, at the largest version, refused with `OutOfRange`; `OutOfRange` for a send with
fewer than three versions left; and `PayloadMissing`. A takeover between the plan and the mark fails the mark's
check on the task's version, and the next plan's fence returns `LeaseLost`; the commits return `Contended` after
eight plans.
