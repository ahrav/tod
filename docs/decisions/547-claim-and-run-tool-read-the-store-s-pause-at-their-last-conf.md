# claim and run_tool read the store's pause at their last conflict
Area: Kernel verbs

`claim` and `run_tool` plan a commit at most eight times, the kernel's `ATTEMPTS`. The last conflict is a `Conflict`
that answers the commit of the eighth plan. Both verbs now take their answer there from one function,
`Kernel::last_conflict` of the gate module, which stands beside `Kernel::unpaused_store`.

| The last conflict is on | What `last_conflict` reads | The answer |
|---|---|---|
| the store's scope row | that row, once more | `Paused` where it holds a pause time, `Unavailable` where it cannot be read or stands out of the store's own shape, `Contended` otherwise |
| any other key | nothing | `Contended` |

Before this change `run_tool` answered so by a closure of its own, from ticket 243, and `claim` answered `Contended`
whatever conflicted its last commit. `claim` now also takes the row ahead of each plan through
`Kernel::unpaused_store`, where it kept its own lines. A grant's commit and the commit of a refusal's note at the
restart bound both check the store's row, and both take the answer of `last_conflict`.

**The count is of plans.** Each plan of `claim` makes a commit or answers the call. A later plan of `run_tool` that finds
the task in another compartment answers `Plan::Retry`: it uses up one of the eight, makes no commit and does not read the
store's scope row. So the commit of the eighth plan can be the call's seventh commit or an earlier one. Where the eighth
plan itself answers `Plan::Retry`, the loop answers `Contended` with no call of `last_conflict`, and `run_tool` checks its
lease behind that. No verb of the kernel moves a task to another compartment.

**Why one function.** The other form was a second copy of `run_tool`'s closure in `claim`. The test of the key decides
whether a further read is made, and a build of `run_tool` that read the row at a last conflict on any key passed every
case of ticket 243. With one function the cases of both verbs judge that one test.

**A pause and its resume.** If both commit between the eighth plan's read of the store's row and its commit, that commit conflicts.
If the final read finds the row unpaused, `claim` answers `Contended`. The same pause and resume can conflict with
several workers' claims. None of those commits grants a lease or writes a note. A claim at the restart bound can
already have stored the alert's text in the blob store before it attempts the note's commit.

**A pause stands ahead of the lease at the last conflict.** Where the last conflict is on the store's row and the row
holds a pause time, both verbs answer `Paused` and commit no record, whatever the lease's state is. A failed read of the
row answers `Unavailable` there in the same way. `run_tool` reads its lease again behind a `Contended` alone. So a
holder that left under its own token, with a pause ahead of the eighth plan's commit, reads `Paused`, and its next call
behind the resume reads `NotLeased`. No verb of the kernel clears a task's holder, so the case plants that row with a raw
put. For `run_tool` this is the one place where `Paused` stands ahead of a refusal of the lease, since each plan reads
the lease first. A cleared holder gives `claim` nothing to refuse.

A token that rose is no such state for `run_tool`. Its fence stands ahead of the check of the store's row, so its eighth
plan's commit is `Fenced` and the answer is `LeaseLost`. `claim` holds no fence and answers `Paused` there.

**What a caller sees.** A claim whose last commit a pause conflicts answers `Paused` where it answered `Contended`, and
`Unavailable` where the row cannot be read there. It makes one more get, of the store's row, so nine of that row in all.
A worker's seeking pass ends `Idle` at such a claim and leaves no cursor, as it does at every claim answered `Paused`.
No stored record changes its form, and `KernelError` keeps its variants.

**The cases.** `pause_racing_a_claim_wins` of `crates/tod-kernel/tests/acceptance_claim_bound.rs` changes at one pin:
behind seven conflicts on the task's row and a pause ahead of the eighth commit, a grant and a note each read `Paused`
with nine gets of the store's row, where each read `Contended`. Four cases are new:

- `a_claims_last_conflict_reads_the_stores_row_on_that_row_alone`, in the same file, for a grant and for a note: eight
  conflicts on the task's row read `Contended` with eight gets of the store's row, one a plan. A store's row that moved
  and holds no pause reads `Contended`, and one out of the store's shape reads `Unavailable`, each with nine gets. A
  note that a rival wrote ahead of the eighth commit reads `Contended` with eight.
- `eight_conflicts_on_the_task_s_row_read_the_store_s_row_once_a_plan`, in
  `crates/tod-kernel/tests/acceptance_p5_tools.rs`: the same eight conflicts under `run_tool`, with eight gets.
- `a_pause_at_the_last_conflict_answers_ahead_of_a_lease_whose_holder_left`, beside it: the row of the holder that left.
- `a_token_that_rose_answers_lease_lost_ahead_of_a_pause_at_the_last_commit`, beside it: behind seven conflicts on the
  task's row, a peer claims past the lease's expiry and then a pause commits, both ahead of the eighth commit. That
  commit is `Fenced`, the call reads `LeaseLost`, and the gets of the store's row count eight.

## Sentences that end here

The landed files keep their bytes.

- `215-claim-refuses-under-the-store-s-pause.md`: "A pause that conflicts the last of the kernel's attempts answers
  `Contended`, the kernel's answer when a call spends its attempts, with nothing granted." It answers `Paused`, with
  nothing granted.
- The same file: "That answer is an exception to acceptance line A4 of the ticket and to its rule R8, by the decision
  panel's ruling of 16 December 2026: a claim that spends all its attempts answers `Contended` whatever conflicted its
  last attempt, grants nothing and writes no record, and the next claim answers by the store's row." The exception ends.
  A claim that spends its attempts still grants nothing and writes no record.
- `215-the-fourteen-cases-of-the-pause-and-the-restart-bound.md`, of case 3: "Case 3 plants seven conflicts on the
  task's version and then a pause ahead of the last of the kernel's eight attempts, for a grant and for a note, each
  answering `Contended` with nothing granted and no note." Each answers `Paused`, with nothing granted and no note.
- `215-claim-refuses-a-task-at-the-restart-bound.md`: "A failed blob put or note lookup answers `Unavailable`, an id past
  the id range `OutOfRange`, and a note's commit that conflicts on every attempt `Contended`; each grants nothing, and
  the task row is unchanged." Where the last of those conflicts is on the store's row, the answer is that of
  `last_conflict`.
- `337-claim-grants-a-task-at-the-restart-bound-behind-a-rest.md`: "This is the order of the checks inside one attempt;
  behind a resting task's refusal, the note's lookup, blob put and commit answer as
  `215-claim-refuses-a-task-at-the-restart-bound.md` states (`Unavailable`, `OutOfRange`, `Contended`, or a fresh
  attempt behind a commit that conflicts)." The order stands. Its `Contended` takes the change of the sentence above.
- `11-the-reference-kernel-s-verb-bodies.md`: "Each transaction gets up to eight plans, and then the verb returns
  `Contended`." For `claim` and `run_tool` a last conflict on the store's row answers by that row.
- `81-run-tool-and-ask-person-have-bodies-and-jobs-and-job-log-joi.md`: "A call whose every plan conflicted answers
  `TaskCancelled`, `LeaseLost` or `NotLeased` where a fresh lease check finds one, and `Contended` otherwise;
  `ask_person` answers the same way." Ticket 243 ended it for a `run_tool` whose last conflict is on a store's row that
  holds a pause or cannot be read, and did not name it. It stands for every other last conflict of `run_tool` and for
  `ask_person`.
- `243-model-call-provider-call-and-run-tool-refuse-under-the-store.md`: "`claim` keeps its own lines." It takes the row
  through `Kernel::unpaused_store`, as the three verbs of that file do.
- The same file, of the order of the answers: "For `run_tool` the lease's refusals and `Refused` stand ahead of it." That
  holds at each plan. At the last conflict `Paused` stands ahead of the lease's refusals, as above.
- `273-a-seeking-pass-ends-at-the-first-claim-that-the-store-s-paus.md`: "A pause that commits inside a claim, between
  its read of the store's row and its commit, is #215's matter and unchanged: the commit fails and the claim plans
  again, and each later attempt answers by the row it reads, `Paused` where the pause still stands and the claim's other
  answers, a grant among them, where a resume committed first; a call whose last attempt fails so answers `Contended`."
  Its last clause ends and the rest stands. A call whose last attempt fails so answers `Paused` where the pause still
  stands, `Unavailable` where the row cannot be read, and `Contended` where a resume committed first.
- The same file: "A claim that a pause committing inside it answers `Contended` is handled as any `Contended` answer:
  where it is the last claim of a full page, the pass ends `Idle` with the cursor behind that page, and the next seeking
  pass under the pause drops that cursor." Such a claim answers `Paused`, and the pass ends there with no cursor. Where
  the resume committed too, the claim answers `Contended` and the sentence stands.
- `472-a-seeking-worker-passes-by-the-tasks-it-knows-to-rest-at-the.md` quotes that sentence of 273 and adds: "Now that
  next pass drops it where it makes a claim, fails a page read or ends its walk. A pass over 64 full pages of known tasks
  moves it on." Both stand for a cursor that a pass left. A claim that answers `Paused` or `Unavailable` leaves none.
