# Staging notes of the labelling seat of cycle 127, bet 1

One entry for each line of the seed list reached. Line numbers are those of the seed list at `ed6fec159206`.
Each run was made once on the worker with `cargo run -j 8 --release --locked --bin tod-sim -- --seed <seed> --case <case>`
in a second clone, by the commands of the step's text, section 5. A capture is standard output without its first line.
Labels are this seat's alone. A defect and a family are named here by the line of their earliest event in arrival order.
The rule this seat used for `repeat_ok`: true where the event is not the first of its defect and holds a case or a
failure id that the defect's first event does not hold; false where it differs from the first event by its seed alone.

## Lines 15 and 16 (cause C01): left the part

- Line 15, seed 31, `sim::i2::one_action_one_write_across_workers`, `end_work(I6.i)`; line 16, seed 45, same case,
  `end_operations(I2.m)`. No build commit named. Status of both: no run (no commit serves).
- What was tried (ruling 2 of 03:22 UTC on 30 December 2026, at most 10 minutes, no plant): every commit of every ref
  of the checkout that touches `crates/tod-sim` with a committer time from 1797129000 to 1797320000 (313 commits) was
  read for a tree that holds the case name under `crates/tod-sim` and the comparison `*at > now` in
  `crates/tod-sim/src/liveness.rs`. None holds both. `90e4458a2`, the first commit with the case, holds `*at >= now`;
  its parent holds `*at > now` and no case. No commit failed as it stood, so both lines leave.

## Cause C07, lines 83 to 86: the run's own code, no plant

Build `0507a1da1332dfeee5667a48c8eb2a883de16310`, clean tree. Fix: commit `a1f3e5066bd4a9959fcc02c2278dda9d8ef3a3fb`,
"Claim grants a task at the restart bound again behind a rest", which changes `Kernel::claim` and adds `resting` in
`crates/tod-kernel/src/leases/mod.rs` (and the worker's loop in `crates/tod-kernel/src/worker/mod.rs`).

| Line | Seed | Case | Printed id | Status | No plant | Bytes | sha256 |
|---|---|---|---|---|---|---|---|
| 83 | 59079 | `sim::i2::one_action_one_write_across_workers` | `end_work(I6.i)` | failed-with-id | none needed | 1774 | d08cc7a5c712e21f50484e5e0a535bbcc929841ac4871b7770df5badb3a1527e |
| 84 | 33663 | `sim::i3::waits_settle_once_under_racing_settlers` | `end_work(I6.i)` | failed-with-id | none needed | 1831 | 1880b890481664f6c078f107c18387bd81b72b5faef37450bcccfb6f56ce7d3e |
| 85 | 37575 | `sim::i3::waits_settle_once_under_racing_settlers` | `end_work(I6.i)` | failed-with-id | none needed | 1817 | 17aa884ca5494763fb28c43bfcbaadcf78a6b83d85375a0c944679104d83250e |
| 86 | 63210 | `sim::i11::each_receipt_and_error_walks_to_the_event_that_started_its_task` | `end_work(I6.i)` | failed-with-id | none needed | 1893 | aa83b8920412be53f8880ee79c832f92e4fb095b9eb3f5af67e9e212eb70eb2d |

Labels: one defect (line 83) of one family (line 83), kind `own`, severity `s2` (a liveness property: a task stays
Running with open work at the run's end). Line 83 `first`. Lines 84, 85 and 86: not first, `repeat_ok` true (another case).
Fix summary: "Kernel::claim (crates/tod-kernel/src/leases/mod.rs) grants a task at the restart bound again once its
rest has passed, so a task that eight lease takeovers left at the bound is taken up and its open work ends (I6.i)."

## Cause C01, lines 17 to 24: one plant on four builds

Plant (one form tried, kept): in `next_move` of `crates/tod-sim/src/liveness.rs` the comparison `**at >= now` of the
filter over the instants is set back to `**at > now`, so the liveness phase picks no instant equal to the store time.
`git status --porcelain`: ` M crates/tod-sim/src/liveness.rs`. `git diff --numstat`: `1 1 crates/tod-sim/src/liveness.rs`.
Case of every line: `sim::i2::one_action_one_write_across_workers`. The fix of the cause is commit
`e6e56067a23ee36a4072104f24a75c0e518184d1`, "Review fixes for the liveness phase, its bound and the verdict", which
wrote `next_move` with `>=`.

| Line | Build | Seed | Printed id | Status | No plant | Bytes | sha256 |
|---|---|---|---|---|---|---|---|
| 17 | `4967d8789084e4c4386902455519cb8dd494ee1c` | 10 | `end_operations(I2.m)` | failed-with-id | passed | 2444 | 27cd31251ffe71c507cc999daba57e21cf62557ff34ea5dbf237304d2d1bb1ad |
| 18 | `4967d8789084e4c4386902455519cb8dd494ee1c` | 15 | `end_operations(I2.m)` | failed-with-id | passed | 2405 | a01b96340098c51d14bab20e6387f7558f662a8f18d7bee06f2e5cb25d008935 |
| 19 | `6e586c500a322659da67e90406098ef1d9450b01` | 199 | `end_work(I6.i)` | failed-with-id | passed | 1708 | a0e5311a4dbad4f5f20a003bb1c39cd04111f2a5271e4187373340c20af6b99d |
| 20 | `d380c0cb8d34592c7243ddc2e5d6bc03b1e72311` | 75 | `end_operations(I2.m)` | failed-with-id | passed | 2415 | 6908619d14ca8e2ec20864c7542de0b7356202bd612bb64dac967e8d54dbba52 |
| 21 | `d380c0cb8d34592c7243ddc2e5d6bc03b1e72311` | 93 | `end_operations(I2.m)` | failed-with-id | passed | 2413 | d3b4d19cf2bc5193cdf8a5f9a2fa78549d584a6303e891023ddd5a2179321d5b |
| 22 | `d380c0cb8d34592c7243ddc2e5d6bc03b1e72311` | 253 | `end_work(I6.i)` | failed-with-id | passed | 1696 | 68f581194dc88e6eebb991184dad1063166d65e742977ec52b6a11dfcfbe59e6 |
| 23 | `d380c0cb8d34592c7243ddc2e5d6bc03b1e72311` | 602 | `end_work(I6.i)` | failed-with-id | passed | 1692 | 31a424f5054164c092a5a5de55a7066ef9af62b7f05ff9af2ef6d0b957b6977e |
| 24 | `70fb51bbaa3fe73c4f1977dab61239d270b7dc89` | 2 | `end_work(I6.i)` | failed-with-id | passed | 1754 | 26b6f687363dd0b885b1face31f5def2896a4bdae0d3567bb641c0ad227b1ec3 |

Labels: one family (line 17) with four defects, one for each build on which the plant stands: defect of line 17
(lines 17, 18), defect of line 19 (line 19), defect of line 20 (lines 20, 21, 22, 23), defect of line 24 (line 24).
Kind `own` by the ruling of 03:22 UTC on 30 December 2026. Severity of each `s2`: the run ends with a Running task
under a lease and Intended operations, a liveness property at the run's end; no stored record is wrong.
`first`: lines 17, 19, 20 and 24. `repeat_ok`: line 18 false, line 21 false, lines 22 and 23 true (another failure id).
Fix summary of each: "The plant sets the comparison in next_move (crates/tod-sim/src/liveness.rs) from >= back to >,
the defect that commit e6e5606 fixed. Without it the liveness phase moves the store clock past a lease expiry equal
to the store time, so the expired lease is taken over and the open work ends (I6.i, I2.m)."

## Cause C02, line 25

Line 25 names `5fcbe0a5ed2c915eef095c2c8a470c4200e844fc`. There cargo ended with no run (status 101, `build-failed`,
with and without the plant): `crates/tod-sim/src/engine.rs` names `EventStatus` with no import. Its child
`096e516679c49471c2b9f411877bcd3e0a6a256e`, the commit that added line 25, names the import again; no file of
`crates/tod-kernel` or `crates/tod-core` differs between the two. This seat took the child as the second candidate,
by the order of default 5, and kept it. This is the seat's decision, with a finding that asks for a ruling.

Plant (one form tried, kept): in `look_again` of `crates/tod-kernel/src/tasks/mod.rs` the call
`settle_under(Some(lease), ..)` is made as `settle_under(None, ..)`, so the further look settles a wait with no lease's fence.
`git status --porcelain`: ` M crates/tod-kernel/src/tasks/mod.rs`. `git diff --numstat`: `1 1 crates/tod-kernel/src/tasks/mod.rs`.

| Line | Build | Seed | Case | Printed id | Status | No plant | Bytes | sha256 |
|---|---|---|---|---|---|---|---|---|
| 25 | `096e516679c49471c2b9f411877bcd3e0a6a256e` | 1351 | `sim::i3::waits_settle_once_under_racing_settlers` | `I6.c, I6.d` | failed-with-id | passed (at `5fcbe0a5e`: build-failed) | 1724 | 8b4e551e7611b75d34f648530ad749e439250298164bc425994ba1af899604f2 |

Labels: defect of line 25, family of line 25 (the family that line 88 shares), kind `planted`, severity `s1` (a
settlement commits without the fence of the lease, an authority crossed: I6.c, I6.d). Line 25 `first`.
Fix summary: "The plant makes look_again (crates/tod-kernel/src/tasks/mod.rs) settle the further look's completion
with no lease, where the kernel passes the verb's lease. Without it the settlement commits under the fence of the
lease, so a lease that lost the task settles nothing (I6.c, I6.d)."

## Causes C03, C04 and C05: lines 30, 31, 32 and 115, build `7b7ff72ae38df6d1585d66abb1cd2df79544a3a8`

Decision files read: `194-the-probe-s-checks-of-the-cases-of-invariant-11-and-the-limi.md`, `194-a-planted-writer-that-records-no-cause.md`.

Plant of C03 (line 30; two forms tried, the second kept): in `settle_under` of `crates/tod-kernel/src/tasks/mod.rs`,
in the branch that puts a wait's completion event as Handled and bound to the wait's task, the settlement also loads
the task's first trace entry and puts it again under its version with `Cause::By(Key::Event(<the completion>))`.
`crates/tod-kernel/src/entries/mod.rs` gains a helper `first_key(task)` that gives the key of the first entry.
Form 1 (dropped): the same put only where the event was unbound before the settlement; seed 4 passed under it (status 0).
`git status --porcelain`: ` M crates/tod-kernel/src/entries/mod.rs`, ` M crates/tod-kernel/src/tasks/mod.rs`.
`git diff --numstat`: `4 0 crates/tod-kernel/src/entries/mod.rs`, `10 0 crates/tod-kernel/src/tasks/mod.rs`.

Plant of C04 (line 31; one form tried, kept): in `World::wire` of `crates/tod-sim/src/world.rs` the gate of a slot that
the world's seats already hold (a refill) is built with the switch `no_cause` off; a first fill keeps the switch.
`git status --porcelain`: ` M crates/tod-sim/src/world.rs`. `git diff --numstat`: `2 1 crates/tod-sim/src/world.rs`.

Plant of C05, T07 (lines 32 and 115; one form tried, kept): in `uncaused` of `crates/tod-sim/src/ports.rs` the puts are
folded into an empty transaction in the place of the one that holds the guards, so the rewrite drops the fence and the checks.
`git status --porcelain`: ` M crates/tod-sim/src/ports.rs`. `git diff --numstat`: `1 1 crates/tod-sim/src/ports.rs`.

| Line | Seed | Case | Printed id | Status | No plant | Bytes | sha256 |
|---|---|---|---|---|---|---|---|
| 30 | 4 | `sim::i11::each_receipt_and_error_walks_to_the_event_that_started_its_task` | `I11.W7` | failed-with-id (form 1: passed) | passed | 3317 | 643374aa0408fc9e1d5ba251b82dc4008663ced8ab25bf4330e268ad8b0047aa |
| 31 | 49 | `sim::i11::a_writer_that_records_no_cause_is_rejected` | `plant.unrejected` | failed-with-id | passed | 1233 | 42be1ce600f3c80ddb4aabe02f4e5ca8b082d978328a8678c8c2d2d4749c1858 |
| 32 | 3 | `sim::i11::a_writer_that_records_no_cause_is_rejected` | `I1.f` | failed-with-id | passed | 2039 | 539243cdfb28ffe756d99cb9107d692c371b1cf34ac0f6e56c7cc9415999829c |
| 115 | 27 | `sim::i11::a_writer_that_records_no_cause_is_rejected` | `I1.f` | failed-with-id | passed | 2500 | 9deec0324bdd0bff2b5559728a4724d151f0c61a9a28610e69a30e3acf60b841 |

Labels. Line 30: defect and family of line 30, `planted`, `s1` (stored trace entries walk to a wrong event: an
invariant of stored state, I11.W7), `first`. Fix summary: "The plant makes settle_under (crates/tod-kernel/src/tasks/mod.rs),
where a settlement puts a wait's completion event as Handled and bound, put the task's first trace entry again with
that completion as its cause (helper first_key in entries/mod.rs). Without it the first entry keeps the event that
started the task, so each receipt and error entry walks to that event (I11.W7)."
Line 31: defect and family of line 31, `planted`, `s3` (the control's verdict alone is wrong: no stored record and no
liveness property is broken), `first`. Fix summary: "The plant makes World::wire (crates/tod-sim/src/world.rs) build
the gate of a slot filled again with the switch no_cause off. Without it every fill and refill carries the switch, so
the planted writer that records no cause is rejected by I11.W7 and the control passes."
Lines 32 and 115: one defect and one family (line 32), `planted`, `s1` (commits apply without their fence and checks:
I1.f). Line 32 `first`; line 115 not first, `repeat_ok` false (another seed alone). Fix summary: "The plant makes
uncaused (crates/tod-sim/src/ports.rs) fold the puts into an empty transaction, so the planted rewrite drops the fence
and the checks. Without it the rewrite keeps every guard and changes the cause of trace entries alone, so a commit
applies only under its guards (I1.f)."

## Cause C06, K02: lines 39 to 46, build `ceaa148cf7836c4b299232ef75448a1a532aecf7`

Plant (one form tried, kept): `put` of `crates/tod-kernel/src/entries/mod.rs` returns the transaction unchanged where
the fact is a receipt, so the commit that confirms an operation stores no receipt entry.
`git status --porcelain`: ` M crates/tod-kernel/src/entries/mod.rs`. `git diff --numstat`: `3 0 crates/tod-kernel/src/entries/mod.rs`.
Case of every line: `sim::i11::each_receipt_and_error_walks_to_the_event_that_started_its_task`. Printed id of each: `I11.W5`.
Status of each: failed-with-id. No plant: each passed.

| Line | Seed | Bytes | sha256 |
|---|---|---|---|
| 39 | 2 | 1966 | 819f0c433c512c63c4c48c36b3c6850b9b0a880b3ef81e3eb47918b45a6bbfd6 |
| 40 | 5 | 1958 | 0541f7a7ecf9529594e00a051f6c43acd0e89864638d95c0f955ac7ab455cc78 |
| 41 | 8 | 1934 | 57f68b7863ac6125ab069b77aa1f79122a59c2eb34ce1a2045619b775a9cd9c1 |
| 42 | 11 | 2010 | f4aed6dbbd82b9925eca961f4dada8f3448c9cf41ae933f734eeb04a052a351a |
| 43 | 12 | 1977 | 91cd83b6ac8e8e759908eeb4d3ce27640a48248e8f20753ca4ba1501d9adf112 |
| 44 | 13 | 2018 | 80529c3b2a6f7faad3ea793ff7f1e9e22ed1d4126cd5e99013ce2c8f3babf119 |
| 45 | 14 | 1951 | 72a52e6defa888dd7453f6d87a589300fe52b5ae7befd274c2edcf418e6da30d |
| 46 | 16 | 1966 | 9ece4fedab33dee84540deab1359458fe74fc08b6b66d14442240994b3d53221 |

Labels: one defect and one family (line 39), `planted`, `s1` (a confirmed operation's receipt has no trace entry: an
invariant of stored state, I11.W5). Line 39 `first`; lines 40 to 46 not first, `repeat_ok` false (another seed alone).
Fix summary: "The plant makes put (crates/tod-kernel/src/entries/mod.rs) return the transaction unchanged for a
receipt fact, so the commit that confirms an operation stores no receipt entry. Without it the outcome's commit holds
the receipt entry, which cites the task's first entry (I11.W5)."

## Cause C08 (K03, line 87) and line 88 of cause C02: the build kept is `0586c68820a77ed7fc61fc5205717cf2bcb1e050`

Both lines name `97f853ecd78c3112ca0fc0ddc2866fea2bfa33b3` "with the guard of ticket 384". Candidates in the order of
the appendix's part 5, item 3, by default 5:
- `97f853ecd78c3112ca0fc0ddc2866fea2bfa33b3`: line 87 no plant passed, with the plant `passed` (status 0); line 88 no
  plant passed, with the plant `passed` (status 0). Not kept.
- `0586c68820a77ed7fc61fc5205717cf2bcb1e050` (the guard's commit, child of `97f853ec`): line 87 no plant passed, with
  the plant failed-with-id; line 88 no plant passed, with the plant failed-with-id. Kept for both lines.
- `f8900996f51c` and `385af869e870`: not tried, since the second candidate served.

Plant of C08, K03 (line 87; one form tried, kept): `put` of `crates/tod-kernel/src/entries/mod.rs` returns the
transaction unchanged where the fact is an error whose row stores `Unknown` (`RefusedNotFinal` or `NoValidAnswer`).
`git status --porcelain`: ` M crates/tod-kernel/src/entries/mod.rs`. `git diff --numstat`: `6 0 crates/tod-kernel/src/entries/mod.rs`.
Plant of line 88: the plant of line 25 (cause C02), laid again: `look_again` of `crates/tod-kernel/src/tasks/mod.rs`
calls `settle_under(None, ..)`. `git diff --numstat`: `1 1 crates/tod-kernel/src/tasks/mod.rs`.

| Line | Seed | Case | Printed id | Status | No plant | Bytes | sha256 |
|---|---|---|---|---|---|---|---|
| 87 | 68 | `sim::i11::each_receipt_and_error_walks_to_the_event_that_started_its_task` | `I11.W6` | failed-with-id | passed | 1960 | 6744df6c6539bebd2fe8f792b74464b8783842284754a9eb598ce85024e84295 |
| 88 | 10115 | `sim::i3::waits_settle_once_under_racing_settlers` | `I6.c, I6.d` | failed-with-id | passed | 1821 | e35f047c61a7de476fa6f1288e11fb630c26d48fa05fb5c47ffbc9835ec9ef79 |

Labels. Line 87: defect and family of line 87, `planted`, `s1` (an Unknown outcome has no trace entry: an invariant
of stored state, I11.W6), `first`. Fix summary: "The plant makes put (crates/tod-kernel/src/entries/mod.rs) return the
transaction unchanged for an error fact whose row stores Unknown, so the commit that stores an Unknown outcome holds
no error entry. Without it that commit holds the entry, which cites the task's first entry (I11.W6)."
Line 88: a new defect (line 88) of the family of line 25, since the planted change stands again on a later build;
`planted`, `s1`, `first`. Fix summary: "The plant of the family's first defect, laid again on the kernel with the
guard of ticket 384: look_again (crates/tod-kernel/src/tasks/mod.rs) settles the further look's completion with no
lease. Without it the settlement commits under the fence of the verb's lease (I6.c, I6.d)."

## Cause C09, line 89, build `acd91d670caec4c080af107804459705c11439ac` (the rig; the kernel is that of `20ad764e`)

Plant (one form tried, kept): in `mark` of `crates/tod-kernel/src/ledger/mod.rs`, the mark of `dispatch`, the
transaction is built without the check of `Key::Scope(ScopeId::STORE)` at the version read; the checks of the chain's
scope rows stay. `git status --porcelain`: ` M crates/tod-kernel/src/ledger/mod.rs`. `git diff --numstat`: `1 1 crates/tod-kernel/src/ledger/mod.rs`.

| Line | Seed | Case | Printed id | Status | No plant | Bytes | sha256 |
|---|---|---|---|---|---|---|---|
| 89 | 94 | `sim::i4::a_bind_and_a_send_commit_under_the_stored_authority` | `admitted.mark` | failed-with-id | passed | 1964 | b2074f7f618d2c6845b748957531687061c3335be3d9e5903c4a3975776d701f |

Labels: defect and family of line 89, `planted`, `s1` (a mark of dispatch commits against a moved store scope row: an
authority crossed), `first`. Fix summary: "The plant makes mark, the mark of dispatch (crates/tod-kernel/src/ledger/mod.rs),
build its commit without the check of the store's scope row at the version read. Without it the mark commits only
while that row holds its version, so a pause of the store between the read and the commit refuses the mark (admitted.mark)."

## Causes C10 (g048, line 90) and C11 (g049, line 91), build `fdf6b194afce09d852562884a724b7540305248c`

Decision file read: `425-a-finish-s-refused-protected-check-is-a-refusal-only-beside.md`.
Plant g048 (one form tried, kept): in the closure `refuse` of `protected_check` in `crates/tod-kernel/src/tasks/finish.rs`
the second read `unchanged(&scope_rows)` is made and its answer dropped; the closure answers `Unproven(ProtectedCheck)` always.
`git diff --numstat`: `2 1 crates/tod-kernel/src/tasks/finish.rs`.
Plant g049 (one form tried, kept): the same closure answers `Unproven(ProtectedCheck)` with no call of `unchanged`.
`git diff --numstat`: `1 1 crates/tod-kernel/src/tasks/finish.rs`. `git status --porcelain` of both: ` M crates/tod-kernel/src/tasks/finish.rs`.

| Line | Seed | Case | Printed id | Status | No plant | Bytes | sha256 |
|---|---|---|---|---|---|---|---|
| 90 | 699 | `sim::i4::a_finish_reads_again_the_counted_rows_its_commit_has_no_room_for` | `unclassified-error` | failed-with-id | passed | 1229 | 3bbba4ed710d1ba2cd3e5f31deb08eb0b1374b8be9a96fd7641275baee2ff5db |
| 91 | 89 | `sim::i4::a_finish_reads_again_the_counted_rows_its_commit_has_no_room_for` | `unclassified-error` | failed-with-id | passed | 1208 | bd3dab7478246ad5339211ff016b9651f1dfd28a20554cbe8433b402e31c7d20 |

Labels. Line 90: defect and family of line 90, `planted`, `s2` (a finish is refused on a state the store never held;
no stored record and no effect is wrong, the step's progress is), `first`. Fix summary: "The plant makes the closure
refuse of protected_check (crates/tod-kernel/src/tasks/finish.rs) read the scope rows again and answer
Unproven(ProtectedCheck) whatever that read gives. Without it a refusal stands only where each scope row still holds
the version first read, and a moved row makes the finish plan again."
Line 91: defect and family of line 91 (another planted change than line 90's), `planted`, `s2`, `first`. Fix summary:
"The plant makes the closure refuse of protected_check (crates/tod-kernel/src/tasks/finish.rs) answer
Unproven(ProtectedCheck) with no second read of the scope rows. Without it a refusal stands only where each scope row
still holds the version first read, and a moved row makes the finish plan again."

## Causes C12 (g068, line 92) and C13 (c365w, line 93), build `eeb4cb4b2f4761a61f4d97eb2f6cd0b726aa65c6` (the rig; the kernel is that of `5cef2db1`); cause C14 (line 94), build `b4a33eb84a8d378ebdbc7aff1c5cb90319b3cfd0` (the rig; the same kernel)

Decision file read: `426-a-size-refusal-of-a-bind-a-mark-and-a-finish-is-a-refusal-on.md`.
Plant g068 (line 92; the first plant that the line names, by default 5; one form tried, kept): in `plan_leased` of
`crates/tod-kernel/src/tasks/mod.rs`, in the size refusal at the end of the plan (`transaction.len() > TRANSACTION_BOUND`),
the second read `stands(&transaction)` is made behind `finds_again(&lookups)` and its answer is dropped, so the
refusal `TooLarge` stands where `finds_again` holds alone. The plants g069 and c629w of the line were not laid.
`git status --porcelain`: ` M crates/tod-kernel/src/tasks/mod.rs`. `git diff --numstat`: `1 1 crates/tod-kernel/src/tasks/mod.rs`.
Plant c365w (line 93; one form tried, kept): in `mark` of `crates/tod-kernel/src/ledger/mod.rs` the condition
`transaction.len() + 1 > TRANSACTION_BOUND && !self.unchanged(&rows)?` loses its second term, so a mark over the bound
plans again (a first mark) or answers `Contended` with no second read of its rows.
`git status --porcelain`: ` M crates/tod-kernel/src/ledger/mod.rs`. `git diff --numstat`: `1 1 crates/tod-kernel/src/ledger/mod.rs`.
Plant of C14 (line 94; one form tried, kept): in `bind_event` of `crates/tod-kernel/src/router/mod.rs`, in the branch
`rows.len() + 3 > TRANSACTION_BOUND`, the second read `unchanged(&rows)` is not made and the bind answers `TooLarge`.
`git status --porcelain`: ` M crates/tod-kernel/src/router/mod.rs`. `git diff --numstat`: `1 1 crates/tod-kernel/src/router/mod.rs`.
Case of the three lines: `sim::i4::a_size_refusal_rests_on_one_state_of_the_chain`.

| Line | Build | Seed | Printed id | Status | No plant | Bytes | sha256 |
|---|---|---|---|---|---|---|---|
| 92 | `eeb4cb4b2f4761a61f4d97eb2f6cd0b726aa65c6` | 209 | `unclassified-error` | failed-with-id | passed | 1165 | 05ac1334a348b5def44a24c13e5462fa6587ceb140b0ebb1337525c45c4b2f62 |
| 93 | `eeb4cb4b2f4761a61f4d97eb2f6cd0b726aa65c6` | 121 | `liveness-bound` | failed-with-id | passed | 6442 | 6b7e9da85d72c6f251ebd54721181e84fc879c6fb9ac2533fc66f94c74f49e21 |
| 94 | `b4a33eb84a8d378ebdbc7aff1c5cb90319b3cfd0` | 134 | `unclassified-error` | failed-with-id | passed | 1210 | 39d2090e9ccd88da2aebb67c82f0ee89940d6112a40a4d350027e335592ca8f7 |

Labels. Each line is the one event of a defect and a family of its own (lines 92, 93, 94), `planted`, `first`.
Severity of each `s2`: lines 92 and 94, a verb over the transaction bound is refused on a state the store never held,
which cuts the step's progress and leaves stored records right; line 93, the run reaches its bound of port calls.
Fix summary of line 92: "The plant makes the size refusal at the end of plan_leased (crates/tod-kernel/src/tasks/mod.rs)
call stands(&transaction) and drop its answer, so a finish over TRANSACTION_BOUND answers TooLarge whether or not
its checked rows still hold. Without it TooLarge stands only where the completion choices and the row expectations
hold again; else the plan is made again."
Fix summary of line 93: "The plant makes mark (crates/tod-kernel/src/ledger/mod.rs) plan again, or answer Contended
behind a first mark, for every mark over TRANSACTION_BOUND, with no second read of its rows. Without it a mark over
the bound plans again only where a row it read has moved, and is refused by its size where the rows held together."
Fix summary of line 94: "The plant makes bind_event (crates/tod-kernel/src/router/mod.rs) answer TooLarge for a bind
whose rows pass TRANSACTION_BOUND with no second read of those rows. Without it the bind reads the rows again and
plans again where one has moved, so TooLarge rests on one state of the chain."

## Causes C15 (g059, line 95) and C16 (g060, line 96), build kept `aaecef3cb18afaa713e29d7f43c6bce70755a04e`; causes C17 (g061, line 97) and C18 (line 98), build `5084ba0deb8bd0b19fe0c922901948e52d10098d` (the rig; the kernel is that of `e50ddda5`)

Decision file named: `467-a-size-refusal-of-a-step-over-the-bound-is-a-refusal-only-wh.md`. The four plants change one line of
`plan_leased` in `crates/tod-kernel/src/tasks/mod.rs`: the condition of the size refusal of a step with intents
(`transaction.len() + intents.len() + events.len() + 1 > TRANSACTION_BOUND`), which reads
`finds_again(&lookups)? && stands(&transaction)? && hold(rest)?`.
Candidates of lines 95 and 96 in the order of the appendix's part 5, item 5, by default 5: `aaecef3cb18a` (the lines'
commit): both lines passed with no plant and failed with their id with the plant; kept. `5084ba0deb8b`: not tried.
Plant g059 (line 95; the first plant that the line names; one form tried, kept): `stands(&transaction)` is called and its answer dropped.
Plant g060 (line 96; the first plant that the line names; one form tried, kept): the term `stands(&transaction)?` is `true`, with no call.
Plant g061 (line 97; one form tried, kept): `hold(rest)` is called and its answer dropped.
Plant of C18 (line 98; one form tried, kept): the whole condition is `true`, so the step answers `TooLarge` by its size with none of the three reads.
`git status --porcelain` of each: ` M crates/tod-kernel/src/tasks/mod.rs`. `git diff --numstat` of each: `1 1 crates/tod-kernel/src/tasks/mod.rs`.
Case of the four lines: `sim::i6::a_step_over_the_bound_is_refused_under_its_lease`. Printed id of each: `unclassified-error`.

| Line | Build | Seed | Status | No plant | Bytes | sha256 |
|---|---|---|---|---|---|---|
| 95 | `aaecef3cb18afaa713e29d7f43c6bce70755a04e` | 721 | failed-with-id | passed | 1170 | 6a6f5b99bf656e22dc13ba328422a951460841c19b4cd7897fb91008ddae8b41 |
| 96 | `aaecef3cb18afaa713e29d7f43c6bce70755a04e` | 537 | failed-with-id | passed | 1197 | 5aaded3d4dadf7366fb79a249adc5b15522d2137ba90a2ae6c34fe8de6651f1e |
| 97 | `5084ba0deb8bd0b19fe0c922901948e52d10098d` | 438 | failed-with-id | passed | 1194 | c0a43e39d60657d3d470f49a66905a5ffe8d7a8882d4ad2db8e680d80f03d56e |
| 98 | `5084ba0deb8bd0b19fe0c922901948e52d10098d` | 115 | failed-with-id | passed | 1178 | f5f0f3ed6b801a8ffcee698ca9eced6bf4bf4e9cd64a91a448b350d50d52ce50 |

Labels. Each line is the one event of a defect and a family of its own (lines 95, 96, 97, 98), `planted`, `first`,
`s2` (a step over the transaction bound is refused on a state the store never held; stored records stay right).
Fix summary of line 95: "The plant makes the size refusal of a step with intents in plan_leased
(crates/tod-kernel/src/tasks/mod.rs) call stands(&transaction), the second read of the guards and waits, and drop its
answer. Without it TooLarge stands only where the completion choices, the guards and waits, and the intents, handled
events and task all hold again; else the step plans again."
Fix summary of line 96: "The plant makes the size refusal of a step with intents in plan_leased
(crates/tod-kernel/src/tasks/mod.rs) take the second read of the guards and waits as holding, with no call of
stands(&transaction). Without it TooLarge stands only where that read and the two others hold; else the step plans again."
Fix summary of line 97: "The plant makes the size refusal of a step with intents in plan_leased
(crates/tod-kernel/src/tasks/mod.rs) call hold(rest), the second read of the intents, handled events and task, and
drop its answer. Without it TooLarge stands only where that read and the two others hold; else the step plans again."
Fix summary of line 98: "The plant makes plan_leased (crates/tod-kernel/src/tasks/mod.rs) answer TooLarge for a step
with intents over TRANSACTION_BOUND by its size alone, with none of the three second reads (finds_again, stands,
hold). Without it the refusal stands only where all three hold; else the step plans again."
