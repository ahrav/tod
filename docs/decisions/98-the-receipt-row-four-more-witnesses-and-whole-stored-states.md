# The receipt row, four more witnesses and whole stored states in the model's directed runs
Area: Formal evidence

Ticket 98 changes `quint/tod_kernel.qnt` in four places that the lead's plan entries name, and no fixed line of
the ledger rows `model-i2`, `model-i3` and `model-i6`.

- **The receipt row.** `recordReceipt` builds the next operation map once and hands `receiptObserved` the state of
  the row it stores, as `outcome` hands `outcomeObserved` its stored row ("The uncertainty history observes the
  stored operation"); before, it handed a literal `Confirmed`. On every enabled step the stored row is
  `Confirmed`, so the model's behaviour and its state graph stay as they were, and a later change of the
  receipt's put now reaches the late-receipt observation.
- **Four witnesses** for the four actions whose loss from `step` left every invariant and every directed run as
  it was ("Each check of the model has a witness and a control, and eight more runs pin what no check
  rejected"). Each is a `val` of `module tod_kernel`, false at the start, whose state only its action reaches.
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
  its version, the operation rows and the held writes), and each run that puts a row ends with it, so a change
  of a field that the run's other expectations leave unnamed fails the run. Each expectation of a run stands on
  a line of its own. The comments that the last model commit of the model's ticket removed to hold 150 lines
  stand again (why directed run 3, the claim race, is not written; the heading of the nine further refused
  steps and the three read-backs), and the heading of the thirty-three runs from the starts `held` and
  `sending` names all of them and the two that start from `init`. `receiptBeforeCancelTest` is new: a receipt
  before the cancel logs no late receipt. `module main` holds 203 lines of its bound of 220 (the lead's ruling
  for this ticket), and the model with its header 405 of its 500.
- **The task edge stays.** `taskEdge` is a fixed line of row `model-i6`, and by the lead's answer to this
  ticket's request no ticket changes a row's statement without a panel round. It admits `Running` to `Done` for
  any value of `opened`, where `machines::task` admits that edge only with no open wait since ticket 58. No path
  of the model reaches the wider edge: `canReadClaim` asks for `Running`, `cancelTask` for `Cancelled`, `park`
  for `Waiting` with `opened` equal to `wait == "Open"`, and `finish`, the one caller that asks for `Done`,
  stands behind its own guard `wait != "Open"` and passes `false`. `finishBesideOpenWaitTest` shows `finish`
  disabled beside an open wait. The gap goes to the lead's list for the next panel on the statements.

**The checks, before and after.** Every run was made on the aarch64 worker under Quint 0.35.0, Apalache 0.63.0
and Java 21, one `quint verify` at a time, each `quint` command in a new scratch directory with `TMPDIR` inside
it, each `quint verify` inside a new network namespace whose one interface is the loopback, and each with
`--apalache-version 0.63.0`, so the 0.63.0 server that the same invocation starts gave every translation; no run
of this ticket goes through `quint compile`. Before is the model of the base, blob `5932c3f47d01` (commit
`f1716f8c`); after is the model at the head of the pull request that adds this entry, blob `e05fd814d7b2`.

| Check | Before | After |
|---|---|---|
| `quint typecheck` | status 0 | status 0 |
| `quint test --main main` | 52 passing | 53 passing |
| decision 7's check | status 0; 28670429 states generated, 5690695 distinct, 0 left on queue, depth 34 | the same four figures, status 0 |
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
counted as lines of `module tod_kernel` and of `module main` changed: `9a23e734` adds the model;
`81ba659c` (50 and 14) makes two witnesses show their schedules; `2375445f` (7 and 0) rewraps the header;
`807d27f4` (66 and 72) changes the mark's path and the directed runs after the review; `aff99a99` (10 and 0)
draws the confirmation's pick from the workers' ids; `307015c3` (0 and 21) and `6593a980` (0 and 40) add
directed runs; `f1716f8c` (16 and 6) has the outcome read the stored row. A result recorded at a commit is a
result of that commit's model blob alone.

**The rerun rule.** A ticket that changes `quint/tod_kernel.qnt` runs, before its change and after it, the type
check, the directed runs, decision 7's check, every witness with each witness's control where it has one, and
every wrong variant against each conjunct and row it is owed against, as the table above does. From this ticket
on it also runs `cargo xtask formal` and `cargo xtask formal --record` at a head that holds its change, so the
model's lane passes there and the record holds the model's new digest; an updated digest alone is no rerun.
