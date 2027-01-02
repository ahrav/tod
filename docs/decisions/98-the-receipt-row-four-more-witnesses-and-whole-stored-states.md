# The receipt row, four more witnesses and whole stored states in the model's directed runs
Area: Formal evidence

Ticket 98 changes `quint/tod_kernel.qnt` in three places that the lead's plan entries name, and no fixed line
of the ledger rows `model-i2`, `model-i3` and `model-i6`; the lead's answer to this ticket's request
`98-first-pr-split` (its first item) puts these corrections in the ticket's first pull request, although the
issue's scope lists no change of the model. The fourth item below records the task edge, which keeps its
bytes.

- **The receipt row.** `recordReceipt` builds the next operation map once and hands `receiptObserved` the state of
  the row it stores, as `outcome` hands `outcomeObserved` its stored row ("The uncertainty history observes the
  stored operation"); before, it handed a literal `Confirmed`. On every enabled step the stored row is
  `Confirmed`, so the model's behaviour and its state graph stay as they were, and a later change of the
  receipt's put now reaches the late-receipt observation.
- **Four witnesses** for the four actions whose loss from `step` left every invariant and every directed run as
  it was ("Each check of the model has a witness and a control, and eight more runs pin what no check
  rejected"). Each is a `val` of `module tod_kernel`, false at the start, whose state only its action reaches.
  The four values stand in `module tod_kernel` beside the eighteen earlier witness values (the sixteen
  witnesses of the sheets, `wOneRow` and `wOneRowStrict`), their addition changes no invariant, action, guard
  or initial state of that module, and the distinct count stays 5,690,695.
  `wRenewed`: a fenced put logged on a `Running` task with no wait and no operation; of the other five fenced
  puts, `registerWait` leaves a wait for good, `requestEffect` and `mark` an operation row for good, `finish`
  the end state `Done`, and `park` needs an open wait. `wParked` and `wFinished`: a `Waiting` and a `Done` task, which `park`
  and `finish` alone put. `wReconciled`: the verdict `Ok` on a `Cancelled` task whose holder holds no token,
  with an idle flight, beside the other worker's send still marked, a `Confirmed` row, no late receipt, both
  workers alive, no expiry and no wait. The holder dropped its token by a stale commit, which needs a token
  the store no longer holds, so a cancel came after its grant. Behind that stale commit the steps with the
  verdict `Ok` that stay enabled are `expire`, `kill`, the other worker's `send` and a confirmation, and each
  conjunct shuts one out of the last step (no expiry, both alive, the send still marked, and `recordReceipt` on
  a cancelled task logs a late receipt), so `reconcile` is the last step.
- **The directed runs of `module main`.** `stores(...)` reads the stored state whole (the task row, the wait and
  its version, the operation rows and the held writes). Each of the sixteen runs that end on an expectation
  and put a row ends with it, and so does `startStateTest`, which puts none, so a change of a field that the run's other expectations leave unnamed fails the
  run, and three of them read it again right after a refused or conflicting step: the refused read again of
  `settleRaceEqualPicksTest`, the refused outcome of `droppedAdmitsRetryTest` and the park conflict of
  `taskVersionConflictsTest`. Five runs keep, beside the store read, the read of a worker's row through the
  worker's own key, `rowOf(w)`, which the base's text held, four as the whole row and
  `supersededRefusalAfterDeliveryTest` as the state alone, which the read here widens to the whole row:
  `supersededRefusalAfterDeliveryTest` (`rowOf("w1")`,
  `Unknown` at version 4), `lostKeepsWriteTest` (`rowOf("w1")`, `Dispatched` at version 2),
  `droppedAdmitsRetryTest` (`rowOf("w2")`, `Confirmed` at version 4), `takeoverAfterKillTest` (`rowOf("w2")`,
  `Confirmed` at version 3) and `cancelThenLateReceiptTest` (`rowOf("w1")`, `Confirmed` at version 4). The store
  read names the row by `ROW`, the one id both workers derive, so it passes where a step changes a worker's own
  id, and the worker-key read fails there. `cancelThenLateReceiptTest` reads the cancelled task's token and state
  (`task.token == 2 and task.state == "Cancelled"`) behind the fenced commit and again, with the whole store,
  behind the receipt. The thirty-seven runs that end on a disabled step (`.fail()`) show that step
  disabled; of them `lostKeepsWriteTest` alone reads the store, and the rest read no whole store. Each expectation of a run stands on
  a line of its own. The comments that the last model commit of the model's ticket removed to hold 150 lines
  stand again (why directed run 3, the claim race, is not written; the heading of the nine further refused
  steps and the three read-backs), and the heading of the thirty-three runs from the starts `held` and
  `sending` names all of them and the two that start from `init`. `receiptBeforeCancelTest` is new: a receipt
  before the cancel logs no late receipt. `module main` held 206 lines of its bound of 220 (the lead's ruling
  for this ticket), which replaces the bound of 150 lines that "Each check of the model has a witness and a
  control, and eight more runs pin what no check rejected" sets, and the model with its header 405 of its 500.
  With the ticket's later runs it held 220 of the 220; the five worker-key reads are five lines more, so the
  bound of `module main` rises from 220 to 225 lines, by the lines added, and `module main` holds 225 of them.
  The lead's goal for the ticket's step `98-read-fixes` gave that bound, and the decision panel ruled it
  (`ask:claude202-p6-module-main-bound`, three seats of three, 15 December 2026): 225 lines for this ticket, by
  the five reads through the workers' own keys.
- **The task edge stays.** `taskEdge` is a fixed line of row `model-i6`, and by the lead's answer to this
  ticket's request no ticket changes a row's statement without a panel round. It admits `Running` to `Done` for
  any value of `opened`, where `machines::task` admits that edge only with no open wait since ticket 58. No path
  of the model reaches the wider edge: `canReadClaim` asks for `Running`, `cancelTask` for `Cancelled`, `park`
  for `Waiting` with `opened` equal to `wait == "Open"`, and `finish`, the one caller that asks for `Done`,
  stands behind its own guard `wait != "Open"` and passes `false`. `finishBesideOpenWaitTest` shows `finish`
  disabled beside an open wait. The gap goes to the lead's list for the next panel on the statements. So the
  comparison of the three edge functions with `crates/tod-core/src/machines.rs` over all 91 pairs that "Each
  check of the model has a witness and a control, and eight more runs pin what no check rejected" records held
  for the core before ticket 58; since ticket 58 the three edge functions agree on 90 of those 91 pairs, the
  task edge on 49 of its 50, all but `Running` to `Done` beside an open wait, and the model's header line that `taskEdge` follows `machines.rs` stands with
  that exception.

**The checks, before and after.** Every run was made on the aarch64 worker under Quint 0.35.0, Apalache 0.63.0
and Java 21, one `quint verify` at a time, each `quint` command in a new scratch directory with `TMPDIR` inside
it, each `quint verify` inside a new network namespace whose one interface is the loopback, and each with
`--apalache-version 0.63.0`, so the 0.63.0 server that the same invocation starts gave every translation; no run
of this ticket goes through `quint compile`. Before is the model of the base, blob `5932c3f47d01` (commit
`f1716f8c`); after is the model before the pull request's review round, blob `e05fd814d7b2`, and the rerun on
the model at its head, blob `a8d729c8382f`, follows the table.

| Check | Before | After |
|---|---|---|
| `quint typecheck` | status 0 | status 0 |
| `quint test --main main` | 52 passing | 53 passing |
| decision 7's check | status 0; 28670429 states generated, 5690695 distinct, 0 left on queue, depth 34; TLC's estimates of a fingerprint collision 7.1E-6 (calculated) and 2.3E-6 (actual fingerprints) | the same four figures, status 0; estimates 7.1E-6 and 1.0E-6 |
| the sixteen witnesses of the sheets, each `--invariant "not(<name>)"` | each `[violation]`, status 1 | each `[violation]`, status 1 |
| `wRenewed`, `wParked`, `wFinished`, `wReconciled` | not in the model | each `[violation]`, status 1 |
| each of the four with its action removed from `step` | not in the model | each complete, `[ok]`, status 0: 4563133, 3538221, 4854767 and 5680451 distinct states |
| the sixteen red runs of the ten wrong variants | each `[violation]`, status 1 | each `[violation]`, status 1 |

The distinct-state count 5690695 that the model's lane pins was found on the models of commits `6593a980bc2f`
and `f1716f8c` and on blob `e05fd814d7b2`; the checker's printed depth can differ between runs with several
search threads, and the count is the figure to pin. The census and the variant runs of the model's strength step
translated the model through `quint compile --target tlaplus`; its entry names neither the Apalache version that
served those translations nor whether those runs stood in a namespace, and they were not repeated here. The
result keeps the label, instance, count, depth and assumption of "The model is checked by TLC on one finite
instance".

**Where each model revision stands.** The model's file changed in these commits before this ticket, each
counted as the added and removed lines of the commit's `git diff` against its parent, split at the line
`module main {`, for `module tod_kernel` and for `module main`: `9a23e734` adds the model; `81ba659c` (46 and
14) makes two witnesses show their schedules; `2375445f` (7 and 0) rewraps the header;
`807d27f4` (62 and 72) changes the mark's path and the directed runs after the review; `aff99a99` (10 and 0)
draws the confirmation's pick from the workers' ids; `307015c3` (0 and 21) and `6593a980` (0 and 40) add
directed runs; `f1716f8c` (16 and 6) has the outcome read the stored row. A result recorded at a commit is a
result of that commit's model blob alone.

**The rerun rule.** A ticket that changes `quint/tod_kernel.qnt` runs, before its change and after it, the type
check, the directed runs, decision 7's check, every witness with each witness's control where it has one, and
every wrong variant against each conjunct and row it is owed against, as the table above does. From this ticket
on it also runs `cargo xtask formal` at a head that holds its change, so the model's lane passes there, and
from the landing of the digest record (the second pull request of this ticket) `cargo xtask formal --record`,
so the record holds the model's new digest; an updated digest alone is no rerun.

**The review round's change and its rerun.** The pull request's first review round added the three whole-store
reads after a refused or conflicting step named above, gave `confirmNeedsWriteTest` the row id `ROW`, and
called the last three runs three read-backs; `module tod_kernel` keeps its bytes. Each read was shown to fail
where its step writes what it may not, by `quint test --main main` on a copy with one step changed to put the
task with a new version tag: a refused `settleRead` (at the pull request's earlier model blob `e05fd814d7b2`
all 53 runs passed; at blob `a8d729c8382f` `settleRaceEqualPicksTest` fails), a conflicting `settleCommit`
beside a `Waiting` task (53 passed; `taskVersionConflictsTest` fails), and a refused `outcome` (both fail, at
`droppedAdmitsRetryTest`). The receipt row's observation has its own wrong-write control: a copy whose
`recordReceipt` stores `Failed` and keeps the rest, checked by `quint verify ... --invariant "not(wLateReceipt)"`
in the loopback namespace. On the base's blob `5932c3f47d01`, whose observer reads a literal `Confirmed`, the
witness is reached, `[violation]` at depth 11, status 1; on blobs `e05fd814d7b2` and `a8d729c8382f` the search completes with no
violation, 34909093 states generated and 6986683 distinct, status 0, so the observation follows the row the
receipt stores.

The whole check ran again on blob `a8d729c8382f` under the same pins and namespace: `quint typecheck` status
0; `quint test --main main` 53 passing; decision 7's check status 0 with 28670429 states generated, 5690695
distinct, 0 left on queue, depth 34, and TLC's collision estimates 7.1E-6 (calculated) and 1.5E-6 (actual
fingerprints); the twenty witnesses each `[violation]`, status 1; the four controls each complete with 4563133,
3538221, 4854767 and 5680451 distinct states, status 0; and the sixteen red runs of the ten wrong variants each
`[violation]`, status 1. The distinct-state count that the lane pins holds on this blob.

**The worker-key reads and their rerun.** The ticket's earlier text of `module main` had put the store reads in
the place of the five `rowOf(w)` reads named above; its step `98-read-fixes` put each back beside its store
read: five lines of `module main`, and `module tod_kernel` keeps its bytes. Each read was shown to fail where a
step changes a worker's id, by `quint test --main main` on a copy with one action changed, on the model's blob
before (`ef832f3fb7ff`) and after (`9010dc906988`); unchanged, each blob passes all 55 runs. An `outcome` that
also gives its worker another id: before, 53 runs pass, and `droppedOutcomeObservationTest` and
`cancelThenLateReceiptTest` fail at worker-key reads they already held; after, `supersededRefusalAfterDeliveryTest`,
`droppedAdmitsRetryTest` and `takeoverAfterKillTest` fail as well. A `send` that does so where the answer is
lost: before, `cancelThenLateReceiptTest` alone fails; after, `lostKeepsWriteTest` fails too. A `recordReceipt`
that gives `w1` another id: before, all 55 pass; after, `cancelThenLateReceiptTest` fails.

By the rerun rule the whole check ran on both blobs, with `quint verify` in the loopback namespace and under
the pins above, and gave the same results on each: `quint typecheck` status 0; `quint test --main main` 55
passing; decision 7's check status 0 with 28670429 states generated, 5690695 distinct, 0 left on queue, depth
34; the twenty witnesses each `[violation]`, status 1; the four controls each complete with 4563133, 3538221,
4854767 and 5680451 distinct states, status 0; and the sixteen red runs of the ten wrong variants each
`[violation]`, status 1. Each run was made once, on the aarch64 worker.

**The task's row behind the fenced commit and its rerun.** The ticket's step `98-task-read-back` put the two
conjuncts `task.token == 2 and task.state == "Cancelled"` back into the expectation of
`cancelThenLateReceiptTest` behind the fenced commit, named above: one line of `module main`, which keeps its
225 lines, and `module tod_kernel` keeps its bytes. The model's blob before is `9010dc906988` and after
`b91eec6b1338`. The read was shown to fail by `quint test --main main --match cancelThenLateReceiptTest`, run
once on a copy of the blob after whose `cancelTask` leaves the task's state as it was and whose `recordReceipt`
sets it `Cancelled`: status 1, 1 failed, at the restored expectation. The break was run on the blob after
alone.

By the rerun rule that step ran every part of the whole check on blob `b91eec6b1338`, on 15 December 2026, each
run once on the aarch64 worker, with `quint verify` in the loopback namespace and under the pins above: `quint
typecheck`, one run, status 0; `quint test --main main`, 55 passing; decision 7's check, one run, status 0 with
28670429 states generated, 5690695 distinct, 0 left on queue, depth 34, and TLC's collision estimates 7.1E-6
(calculated) and 2.2E-6 (actual fingerprints); the twenty witnesses, twenty runs, each `[violation]`, status 1;
the four controls, four runs, each complete with 4563133, 3538221, 4854767 and 5680451 distinct states, status
0; and the sixteen red runs of the ten wrong variants, each `[violation]`, status 1. Each status and each count
of states equals the one stated above for blob `9010dc906988`, the before side. At the tree that holds the
change `cargo xtask formal` printed the four `pass` lines, the model's with 5690695 distinct states, and
`formal: digest stale: model: quint/tod_kernel.qnt`, status 1; `cargo xtask formal --record` there printed the
four `pass` lines and `formal: digests recorded`, status 0; and at the tree that holds that record `cargo xtask
formal` printed the four `pass` lines and `formal: digests current`, status 0.
