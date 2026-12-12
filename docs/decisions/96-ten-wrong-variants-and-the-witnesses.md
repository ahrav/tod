# Ten wrong variants and the witnesses
Area: Formal evidence

Each wrong variant changes one line of a copy of the model in a new scratch directory, and runs as `timeout
--kill-after=10 300 quint verify <copy> --main main --backend tlc --apalache-version 0.63.0 --invariant <X>`
against its named conjunct alone, against its row's invariant where the ledger's `mutant.expect` or its sheet
names that invariant, and, for the two variants of `model-i3`, against `not(hist.appliedTwice)` alone: sixteen
runs. A variant that violates a named conjunct violates its row's invariant, since the invariant is the
conjunction of its conjuncts.

| Variant, by the definition it changes | Runs against | Clause the trace's last state shows |
|---|---|---|
| `opId` (salt from the worker) | `oneRow`; `i2` | `oneRow`: two rows, one under each worker's id |
| `destinationKey` (key from the worker) | `oneWrite` | two held writes for the action |
| `markSource` (admits `Unknown`) | `noMarkFromUnknown` | `hist.admits` holds `Unknown` |
| `refusedTarget` (always `Failed`) | `noFalseFailure` | a `Failed` row beside its held write: a first send is refused, the other worker's send again lands, then the refused send's outcome commits |
| `uncertainDeliveryTarget` (`Failed`) | `unknownIfUnestablished` | `hist.uncertain` holds `Failed` after a lost answer, beside the held write |
| `settleEligible` (always `true`) | `firstStands`; `i3`; `not(hist.appliedTwice)` | `TimedOut` over a first `Completed`; a second applied settlement |
| `settleWaitVersionOK` (always `true`) | `firstStands`; `i3`; `not(hist.appliedTwice)` | a stale commit's pick over the first settlement; a second applied settlement of one pick |
| `fencePasses` (always `true`) | `fencedPuts`; `i6` | `hist.fenced` holds `(1, 2)` |
| `grantToken` (the read token) | `grantsRise` | `hist.grants` holds `(0, 0)` |
| `claimVersionOK` (always `true`) | `distinctGrants` | both workers hold token 1 |

Each of the sixteen runs printed `Error: Invariant q_inv is violated.` and a line that starts `[violation] Found
an issue`, with status 1, inside its limit. The runs were made again at commits `307015c35d9f` and `6593a980bc2f`
with the same result. With several search threads the checker can report another short trace to the same clause in
another run: for `settleWaitVersionOK` against `firstStands` one run printed two readers with different picks and
another one reader whose commit lands after `cancelWaits`. Under the `markSource` variant a mark from `Unknown`
raises the operation's version without end, so no variant runs with all three invariants or to completion.

Each witness of the three sheets' witness plans is a named `val` of `module tod_kernel`, false at the start. The
checker shows each on its negation, `--invariant "not(<name>)"` in place of the three invariants with a limit of
300 seconds: `wUnknownStored`, `wRetryMark`, `wLateReceipt`, `wFirstRefusal`, `wSupersededRefusal` and
`wMarkableUnknown` (row `model-i2`); `wFirstCompleted`, `wFirstTimedOut`, `wFirstCancelled`, `wResettled` and
`wSettleRace` (row `model-i3`); `wTakeoverAfterKill`, `wStaleRefused`, `wFencedPut`, `wClaimRace` and `wRegrant`
(row `model-i6`). Each printed a line that starts `[violation] Found an issue`, with status 1, at commit
`aff99a990834` and again at commits `307015c35d9f` and `6593a980bc2f`. The sheet's
`wOneRow` and its strict form `wOneRowStrict` are shown by directed run 1, not by a checker run.

Three witnesses are narrower than the sheets' bare predicates, each for a stated reason. `wRetryMark` adds to the
sheet's `hist.admits.contains("Dispatched")` that one worker's first mark is still in flight beside the other
worker's send again, so a state where the first sender was killed or its send was already answered does not
satisfy it. `wStaleRefused` adds a `Running` task and the grants `(0, 1)` and `(1, 2)` to the sheet's
`hist.refused`, because a cancel also refuses a holder (claim, `cancelTask`, `staleCommit`) and the sheet's
schedule is a takeover. In `wRegrant` no holder was refused, and a worker holds a nonzero token only after its own
grant, since `kill` keeps the token and only `staleCommit` drops one: so the other worker's zero token, with no
refusal, shows that one worker took both grants.

Fifty-two directed runs stand in `module main`, each named with the suffix `Test` and selected by `quint test
quint/tod_kernel.qnt --main main`. A run may check a state in its middle with `.expect(...)`, and
`.then(<action>.fail())` checks that an action is disabled. Each run is evidence for its own schedule:

- `takeoverKeepsOneRowTest` (run 1): w1 claims and requests the effect, the lease expires, w2 claims. It expects
  the strict form of `oneRow`, `wOneRowStrict`: the sheet's predicate `wOneRow` and `me("w1").held == 1 and
  hist.grants == Set((0, 1), (1, 2)) and hist.fenced == Set((1, 1))`, which fixes that w1 made the row before
  the takeover. The sheet's predicate alone is also reached by a trace in which w2 makes the row itself after a
  kill. The run goes on with w1's `staleCommit`, which ends in `Fenced`, sets `hist.refused` and leaves the task,
  the wait and the operation row as they stood, and with w2's first mark, after which `hist.fenced` is
  `Set((1, 1), (2, 2))` and `hist.admits` is `Set("Intended")`.
- `settleRaceTest` (run 2): both workers read the `Open` wait at one version with different picks; w1 commits
  and w2's commit ends in `SettleConflict`. It expects `wSettleRace`, and checks both pending reads before the
  commits with `hist.fenced == Set((1, 1))` from the registration, w1's `Completed` with wait version 2 after
  its commit, and the whole task row after each commit. The
  checker's trace for `wSettleRace` read one pick for both workers in one run and different picks in another, so
  this run is the evidence for the sheet's schedule.
- `settleRaceEqualPicksTest` (run 4): the schedule of run 2 with one pick for both workers. It expects
  `not(hist.appliedTwice) and waitV == 2`, `SettleConflict` as the verdict with the first pick standing and the
  task row unchanged. Two further `TimedOut` reads by w2 each return `Refused` and leave the completed wait at
  version 2, including when `hist.resettled` is already true.
- `droppedOutcomeObservationTest`: w2 dies while w1's first send is marked. The dropped send leaves no write.
  After the outcome, the uncertainty history contains the stored row's state and `unknownIfUnestablished` holds.
- `supersededRefusalTest`: the checker's trace for `wSupersededRefusal` (a first send refused after the other
  worker's send again raised the row's version, before that delivery lands), with w1 as the first sender, carried
  on by w1's outcome. It expects the row `Unknown`, no held write, w2's send still in flight and `hist.uncertain`
  equal to `Set("Unknown")`. The witness stops before the outcome because the ghost history keeps no refusal
  flag: after the outcome the state reads the same as a dropped send's, so this run is the evidence for the
  stored `Unknown`.
- `supersededRefusalAfterDeliveryTest`: the same refusal with w2's delivery landing before w1's outcome. It
  expects the row `Unknown` beside the held write.
- `lostKeepsWriteTest` and `droppedAdmitsRetryTest`: one takeover schedule that differs only in w1's answer.
  After `lost` the write is held and w2's send again is disabled while the row is still `Dispatched`; after
  `dropped` no write is held and w2's send again is admitted with no saved version. The second run goes on with
  w2's delivery, `reconcile` confirming the row, w2's own outcome refused by the edge (`Refused`, the row
  `Confirmed` as it stood) and w2's `finish`.
- `takeoverAfterKillTest`: the schedule of `model-i6`'s first witness, w1 killed holding its lease before the
  expiry and before w2's claim read, then w2's grant. It expects `wTakeoverAfterKill`; the checker's trace for
  that witness killed its holder after the expiry and after the successor's read in one run and before both in
  another, so this run is the evidence for the sheet's order. w2's clean first send is then delivered, and its
  outcome stores `Confirmed` with the write held.
- `taskVersionConflictsTest`: conflicts on the task's version alone. w1's `renew` lands between w2's claim read
  and its commit, which ends in `ClaimConflict` with the task row as `renew` left it and `hist.fenced` at
  `Set((1, 1))` from the renewal; w1's `park` lands between
  w2's settle read and its commit, which ends in `SettleConflict` with the wait version unchanged; w2's settle read
  again then commits and wakes the parked task to `Pending`.
- `cancelThenLateReceiptTest`: a lost answer stores `Unknown`, the cancel raises the token to 2, w1's next fenced
  verb ends in `Fenced`, and a receipt after the cancel confirms the row and sets `hist.late`.
- Six runs each end in `.fail()` on a step that a sheet disables, at a state where the step's other guards
  hold. `requestAtLookupHitTest`: w2's `requestEffect` at the state of `wOneRowStrict`, where the row stands
  under w2's derived id. `claimCommitNeedsReadTest` and `settleCommitNeedsReadTest`: a commit by the worker
  that read nothing, after the other worker's claim or settlement. `secondKillTest`: a kill after a kill.
  `confirmNeedsWriteTest`: `reconcile` on a `Dispatched` row whose request was dropped, so no write is held.
  `refusalBesideWriteTest`: a `refused` answer for w2's send again after w1's first send was delivered.
- `earlyRegistrationAndFinishLogFenceTest` and `parkLogsFenceTest` read `hist.fenced` after an early
  registration under token 1 and a `finish` under token 2, and after a `park` under token 2, each the first
  fenced put under its token.
- Thirty-three runs each try one step that one more guard refuses, at a state where the step's other guards hold,
  from two shared starts that `quint test` does not select (`held`: w1 holds token 1; `sending`: w1's marked send
  is in flight). Nine try a start under the start bound, with the worker's own send in flight or its read pending
  (`...WhileSendingTest`, `...WhileReadingTest`); five try a fenced action on a task that is not `Running`
  (`...OffRunningTest`); six try fenced puts by a dead holder whose token still matches, and one tries
  `staleCommit` by a dead holder whose token a takeover superseded (`...ByDeadHolderTest`); nine try an
  `expire` with no holder and on an expired lease, a renewal before the
  expiry, a `staleCommit` by the current holder, a `park` with no open wait, a `finish` beside one, a cancel of a
  `Done` task, `cancelWaits` on a task that is not `Cancelled`, and a claim read under another worker's live
  lease. Three read a put back: what a kill clears of a flight and of a pending read (`killClearsFlightTest`,
  `killClearsReadTest`), and a `finish`'s version raise, which turns a claim read before it into a `ClaimConflict`
  (`finishRaisesVersionTest`). `takeoverAfterKillTest` also reads that an outcome clears the saved version.
- The claim race needs no directed run (run 3): the checker's trace for `wClaimRace` is the two readers'
  schedule, both workers reading version 1 at base token 0, w1's grant, then w2's `ClaimConflict` with no put.
