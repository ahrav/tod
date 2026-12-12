# Each check of the model has a witness and a control, and eight more runs pin what no check rejected
Area: Formal evidence

The model's ticket adds three kinds of check: the ten conjuncts of `i2`, `i3` and `i6`, the eighteen witness
`val`s, and the directed runs. Its strength step asked of each one a sentence, a run that reaches the states the
sentence speaks about, and a deliberate change that the check must reject. The ten owed variants are the controls
of the ten conjuncts. Beside them the step tried one-change variants of the written lines, each a copy of the
model in a scratch directory: a guard dropped, a put or a verdict changed, a ghost write dropped, a helper
changed, an action removed from `step`. Each copy ran through `quint test` and through TLC on the translation
that `quint compile --target tlaplus` gives, with the TLC of the pinned Apalache distribution, deadlock checking
off and one `INVARIANT` line a conjunct, so the checker names the conjunct it found violated; the ticket's own
commands gave every figure that an entry above records. A variant counts as rejected by a conjunct, by a directed
run that fails, or by a witness whose negation then holds on the complete graph. A variant that only moves the
distinct-state count is rejected by no check of this ticket; the records ticket pins that count in the model's
lane.

What the variants showed, and what this entry decides:

- **Every conjunct rejects a change at each place it speaks about.** `fencedPuts` rejects the fence dropped from
  each of the six fenced actions, one at a time, so each action's ghost write observes its own put. `firstStands`
  rejects a registration over a standing wait, a cancel of a settled wait, and a settlement whose ghost write or
  version raise is dropped. `noMarkFromUnknown` rejects a mark with no source test. `noFalseFailure` and
  `unknownIfUnestablished` reject a refused answer that leaves a write, a mark that raises no version, a send
  again that saves a version, an outcome that reads its own saved version, and a request that replaces a standing
  row: the new `Intended` row restarts at version 1, so a later first mark can land on the version an earlier
  mark saved. `grantsRise` rejects a cancel that raises no task version, under which a claim read before the
  cancel still commits its grant.
- **A ghost write can go missing with every invariant still true.** With the grant's, the mark's admission, the
  stale refusal's or a fenced put's ghost write dropped, the conjunct that reads that history holds on every
  state because it has nothing to read. The witnesses reject the first three (`wRegrant` and `wClaimRace`,
  `wRetryMark`, `wStaleRefused` become unreachable), which is why a witness run is part of the check. The fence
  history of `renew`, of both registrations, of `park`, of `finish` and of `mark` was read by no run, and the
  two witnesses that read `hist.fenced` are satisfied by another action's put; the runs now read it at the
  first fenced put under a token (`taskVersionConflictsTest`,
  `settleRaceTest`, `earlyRegistrationAndFinishLogFenceTest`, `parkLogsFenceTest` and run 1), and run 1 also
  reads `hist.refused` and `hist.admits`.
- **Two witnesses rested on a guard that nothing rejected.** With `claimCommit` or `settleCommit` enabled for a
  worker that read nothing, `wClaimRace` and `wSettleRace` are reached by one reader, and every invariant and
  run passed. `claimCommitNeedsReadTest` and `settleCommitNeedsReadTest` now reject both variants, so the two
  witnesses' states need two readers.
- **Four sheet rules that no check observed now have a run.** A request at the successor's lookup hit
  (`requestAtLookupHitTest`, at the state of `wOneRowStrict`), a lookup or receipt with no held write
  (`confirmNeedsWriteTest`; `reconcile` and `recordReceipt` share `confirmable`), a refusal beside a held write
  (`refusalBesideWriteTest`) and the bound of one kill (`secondKillTest`).
- **An action missing from `step` fails no directed run,** since a run calls its actions by name. The witnesses
  reject the loss of `claimRead`, `claimCommit`, `expire`, `kill`, `staleCommit`, `registerWait`, `settleRead`,
  `settleCommit`, `cancelTask`, `cancelWaits`, `requestEffect`, `mark`, `send`, `outcome` and `recordReceipt`,
  each of which leaves a witness unreachable; the loss of `renew`, `park`, `finish` or `reconcile` moves only
  the distinct-state count.

The lead then ruled on where further runs stand: the bound of 500 lines is the model's, `module tod_kernel`, which
held 383 lines with the file's header at `6593a980bc2f`; the directed runs of `module main` are the model's tests and count apart,
up to 150 lines, and one run is written for each guard that no check rejected. `module main` now holds 150 lines.
Before the strength step 56 of the 134 variants passed every check and two gave no verdict inside the search
limit; after its first eight runs 45 passed, and after the thirty-three further runs and the clause in
`takeoverAfterKillTest` 13 do. The 13: eight lines that another line implies, which leave the graph as it is and
so can fail no run (`mark`'s test that the task is not `Cancelled`, since the cancel's token raise already fences
the mark; a first mark's edge test; the state a send again writes; the liveness tests of `send` and `outcome`,
since a kill clears the flight; the source states and the edge test of a lookup, which imply each other; the early
registration's edge test, a constant); a start state with its expiry flag set, which passes the checks but has
a different reachable state set (the ordinary model cannot reach an expired task with no holder); and
`renew`, `park`, `finish` or `reconcile` removed from `step`, which no run can see and which need a witness each:
the lead gave those four witnesses to the records ticket, which pins the distinct-state count. The two variants
with no verdict inside the search limit (`claimRead` with no `canReadClaim` test, the start bound dropped at
`mark`) are now rejected by a run.

The core's three edge functions and the model's agree on every input: a scratch test printed `machines::wait`,
`machines::operation` and `machines::task` over all 91 pairs of states (16, 25 and 50 with the open-wait flag),
and a scratch run compared `waitEdge`, `opEdge` and `taskEdge` with that table; the run failed when three entries
were flipped. Neither file is committed, and the comparison is no link: the model's actions, their guards and the
kernel's verbs are compared by no check, as the entry on the check states.
