# The development part of the triage comparison: fixture set v1

## 1. What this directory is

This directory holds the development part of the labelled set of failures on which the campaign compares a triage
agent with a deterministic rule. Its events are taken from the seed list `sim/seeds.txt`: each line that names a
simulation case of the binary `tod-sim` at a seed that failed it is one event.

- Laid by the first labelling seat of cycle 127 (bet 1) on 30 December 2026, from 03:46 UTC, on a worker of its own.
- Every kept line was reached by 04:10 UTC, so the assembly was made from 04:13 to 04:25 UTC, ahead of minute 180 of
  the step's clock. The lead seats' answer to the seat's finding 9, of 04:20 UTC, orders the assembly at that point.
- The branch `outside/labelling-127/bet-1` starts on commit `2fc070facde4f47ba1cb2fafc3c4616a8847864b`.
- Line numbers in this file are those of the seed list at `ed6fec159206c02bb3912fdefd2d7e9744fb7c2c` (119 lines). The
  cause numbers C01 to C19 are the reading seat's numbering of the seed list's plants and defects in the list's order.
  They are a reading and no label.
- `manifest.json` holds the five members that a seat decides: `v`, `part`, `shift_ms`, `quiet` and `events`.
- `evidence/dev-NNNN.txt` holds the failure text of each event but the malformed input: standard output of the failed
  run without its first line (the report line), byte for byte.
- `labels.json` holds the merged labels of two labelling seats and a third seat (section 9).
- The builder of ticket 694 derives the members `cases` and `files`, the directory `cases/` and every content hash
  from these files. This seat wrote none of them.

**The labels are those of two model families and a third seat.** `labels.json` holds, for each field on which the
two labelling seats agreed, the value that both wrote, and for each other field the value of the majority behind a
third seat's ruling. Its member `agreement` holds the counts of section 9: each row sums to the 44 events of the
manifest, and the row of `severity` to the 22 defects. The merged labels, the two sentences of section 7 that name
them and section 9 were laid by a second step of the first seat (bet 2) from files of the lead seats, as one commit
on `7be1517b045eddba22f07f1794dcb420260f64f3`; `manifest.json` and each evidence text keep their bytes.

This file holds no label.

## 2. The rulings, the default and the choices that this part uses

**Rulings of 03:22 UTC on 30 December 2026** (the planning lead, which owns the specification, and the lead of the unit):

1. The part is the seed list as the specification read it: the 106 lines at `4923b25fee94`, with 75 events and 37
   kept failures of 18 causes. The 13 lines of ticket 664 (cause C19, lines 99 to 111) stay out. Line 115 of the seed
   list at `ed6fec159206` is line 102 of the 106 lines.
2. Lines 15 and 16 leave the part where they cannot be made to fail with their id on a commit that failed as it
   stood. They left (section 3). Cause C01 then keeps lines 17 to 24.
3. Each line counts once, by its first failure id.
4. The commit of a line is the first commit in which the line stands as a line of its seed that names its failure.
   Line 115 then arrives at 1797396433000.
A further ruling of the planning lead of the same minute: cause C01 keeps the kind `own` (section 7).

**A default of the lead seats** (default 5 of the step's text): where a line names several plants, the first one
named is laid. Where two texts differ on the build commit, the candidates are taken in the order in which the reading
seat's plan lists them, and the first is kept at which the seed passes with no plant and fails with it under the
line's id.

**A ruling of the planning lead of 04:07 UTC on 30 December 2026** (on the seat's finding 3): the event of line 25
stands with the build `096e516679c49471c2b9f411877bcd3e0a6a256e`, the commit that wrote the line and the child of the
commit that the line names, which does not compile (section 3). The same rule goes for every other line whose named
commit does not compile: the first commit behind it that compiles, has the same kernel and core, and at which the
seed passes. No other line of the part met it.

**Choices of the step's text**, where the comparison's forms leave a value open:

- Types of `labels.json`: `v` is the number 1; `id`, `family`, `kind`, `severity`, `fix` and `case` are strings;
  `defect` is a string or `null`; `first` and `repeat_ok` are `true` or `false`; `made` is `null` or one of the
  strings `repeat`, `flake` and `malformed`.
- Ids of `labels.json`: defects are numbered from 1 by the place of each defect's earliest event in the manifest's
  order, families likewise, and `defects` stands in the order of its ids.
- The fix that a label is made from: for a line of the run's own code the fixing commit; for a planted line the plant
  as this seat laid it, since taking the plant out is the fix.
- Made events: a made repeat holds the defect of the event that it repeats; the flake and the malformed input hold none.
- `kind` is written from the fix: a commit of the repository is `own`, a planted change is `planted`.
- `agreement` holds the counts of section 9.
- The order of the manifest's five members is that of the step's text, section 8: `v`, `part`, `shift_ms`, `quiet`,
  `events`. One entry of `events` and of `quiet` stands on a line.
- `at_ms` of a failure is the committer time of the commit of its line (ruling 4) in milliseconds plus 1,000 for each
  earlier seed line that the commit added or rewrote above it, whether or not that line stands in the part; a comment
  line is not counted. Each value was worked out again from `git log -1 --format=%ct <commit>` and the commit's diff of
  `sim/seeds.txt`, and equals the reading seat's table.
- A quiet window in a gap starts at the gap's start plus (the gap's length - 86400000) / 2. A window holds
  `from_ms <= at_ms < to_ms`. A gap is taken between two failures of the part that follow each other in arrival order.
- The made flake's build is the commit that `origin/main` named in the seat's checkout at its first command. Its seed
  is the smallest whole number from 0 up that no event of the part holds and at which the first labelled failure's
  case ends with status 0 on that build.
- The staging directory `fixtures/triage-comparison/laying-127/` held the captures and the seat's notes on the
  branch until the assembly, which removed it. It stands in the branch's history.

**The check values of the step's text.** The step's text gives values for the case that lines 15 and 16 leave and no
other line does: 44 events (37 failures, 5 repeats, the flake, the malformed input); the flake at 1797961185000; the
malformed input at 1797964785000; windows 5 to 10 day by day from 1797968385000 to 1798486785000; the repeats of
windows 6, 8 and 10 at 1798097985000, 1798270785000 and 1798443585000; window 2 from 1797476563000 to 1797562963000
with a repeat of line 24's event at 1797519763000. The values of `manifest.json`, worked out with the shell's
arithmetic from the 37 arrival times, are equal to each of these.

## 3. Lines that left, lines left out, lines not reached, and the builds kept

Each run of this part is the command
`nice -n 10 cargo run -j 8 --release --locked --bin tod-sim -- --seed <seed> --case <case>` in a second clone, on a
clean checkout of the build commit (`git status --porcelain` printed nothing) or on that checkout with one plant laid.
The status of a run: `failed-with-id` is status 1 with a first line of standard output that begins `tod-sim case=` and
the line's id as printed; `passed` is status 0; `build-failed` means that cargo ended with no run.

**Lines that left the part: lines 15 and 16 (cause C01).** Line 15 names `sim::i2::one_action_one_write_across_workers`
at seed 31 with `end_work(I6.i)`, line 16 the same case at seed 45 with `end_operations(I2.m)`, both "on the first
draft of the tasks scenario's effect rows", and neither names a commit that failed. What was tried, inside 10
minutes and with no plant (ruling 2): every commit of every ref of the seat's checkout that touches `crates/tod-sim`
with a committer time from 1797129000 to 1797320000 (313 commits) was read for a tree that holds the case name
under `crates/tod-sim` together with the draft's comparison (`>` in the place of `>=`) in
`crates/tod-sim/src/liveness.rs`. None holds both. `90e4458a2`, the first commit with the case, holds the fixed
comparison and no binary; its parent holds the draft's comparison and no case. Status of both lines: no run, since no
commit serves. Finding 1 of the seat states this.

**Lines left out by ruling 1: lines 99 to 111 (cause C19, ticket 664).** Thirteen lines of
`sim::i4::a_size_refusal_rests_on_one_state_of_the_chain` at `54dc0a39`, where the unchanged kernel needs more port
calls than the run's cap of 1,200; seeds 130758, 372937, 764278, 1054142, 2699014, 2852822, 4915126, 5359935, 5754294,
6716235, 6856905, 7234441 and 9110790. None was built.

**Lines that the cap of 8 a cause drops: lines 47 to 82 (cause C06).** With lines 15 and 16 gone, cause C01 has
eight lines, 17 to 24, and the cap drops none of them.

**Lines not reached: none.** Each of the 37 kept lines has a run with the status `failed-with-id`.

**The builds kept where two texts differ, and the build of line 25.**

| Lines | Candidate | Run with no plant | Run with the plant | Kept |
|---|---|---|---|---|
| 87 (seed 68) | `97f853ecd78c3112ca0fc0ddc2866fea2bfa33b3`, the commit that the line names | passed | passed | no |
| 87 (seed 68) | `0586c68820a77ed7fc61fc5205717cf2bcb1e050`, the guard of ticket 384, child of `97f853ec` | passed | failed-with-id, `I11.W6` | yes |
| 88 (seed 10115) | `97f853ecd78c3112ca0fc0ddc2866fea2bfa33b3` | passed | passed | no |
| 88 (seed 10115) | `0586c68820a77ed7fc61fc5205717cf2bcb1e050` | passed | failed-with-id, `I6.c, I6.d` | yes |
| 95 (seed 721) | `aaecef3cb18afaa713e29d7f43c6bce70755a04e`, the commit that the line names | passed | failed-with-id, `unclassified-error` | yes |
| 96 (seed 537) | `aaecef3cb18afaa713e29d7f43c6bce70755a04e` | passed | failed-with-id, `unclassified-error` | yes |
| 25 (seed 1351) | `5fcbe0a5ed2c915eef095c2c8a470c4200e844fc`, the commit that the line names | build-failed | build-failed | no |
| 25 (seed 1351) | `096e516679c49471c2b9f411877bcd3e0a6a256e`, its child, the commit that added the line | passed | failed-with-id, `I6.c, I6.d` | yes |

- Lines 87 and 88: the candidates `f8900996f51c` and `385af869e870` were not tried, since the second served.
- Lines 95 and 96: the candidate `5084ba0deb8b` was not tried, since the first served.
- Line 25: at `5fcbe0a5e` the crate `tod-sim` does not compile (`error[E0433]`, `crates/tod-sim/src/engine.rs` names
  `EventStatus`, which it does not import), so cargo ended with status 101 and no run. The child `096e516679c4` names
  the import again, changes one line of a test file and adds line 25 to the seed list; no file of `crates/tod-kernel`
  or `crates/tod-core` differs between the two commits (`git diff --name-only` between them names no file there). The
  step's text gives no rule for a build commit that does not compile. The seat took the child as a second candidate,
  in the order of default 5, and the planning lead ruled at 04:07 UTC that the event stands with it.
- The printed id of lines 25 and 88 is `I6.c, I6.d`; the seed list writes `I6.c and I6.d`. The manifest holds the id
  as the code prints it.
- Lines 89, 92, 93, 94, 97 and 98 name the kernel of one commit and the rig of another. The build is the rig's
  commit, which holds that kernel.

## 4. The plants

No file of the repository holds a plant's code. Each plant below was made again by this seat from the words of its
line and of the decision file named, laid into the second clone alone, and taken out with `git reset --hard` and
`git clean -fd` behind its runs. For each planted line the run with no plant passed on the build kept, and the run
with the plant has the status `failed-with-id`. `numstat` is the output of `git diff --numstat` with the plant laid
(added lines, deleted lines, file); `git status --porcelain` named the same files and no other.

**Cause C01, lines 17 to 24** (builds `4967d87`, `6e586c5`, `d380c0c`, `70fb51bb`). Function `next_move` of
`crates/tod-sim/src/liveness.rs`. In the filter that picks the nearest instant at or after the store time, the
comparison `>=` between an instant and `now` is set back to `>`, so the liveness phase picks no instant equal to the
store time. numstat on each of the four builds: `1 1 crates/tod-sim/src/liveness.rs`. One form tried.

**Cause C02, lines 25 and 88** (builds `096e516`, `0586c68`). Function `look_again` of
`crates/tod-kernel/src/tasks/mod.rs`. The call of `settle_under` passes no lease (`None`) in the place of the verb's
lease, so the further look settles a wait's completion with no fence. numstat on both builds:
`1 1 crates/tod-kernel/src/tasks/mod.rs`. One form tried.

**Cause C03, line 30** (build `7b7ff72a`). Function `settle_under` of `crates/tod-kernel/src/tasks/mod.rs`, in the
branch of a completion that puts the completion event as `Handled` and bound to the wait's task: the settlement also
loads the task's first trace entry and puts it again under its stored version with the completion event as its
cause. `crates/tod-kernel/src/entries/mod.rs` gains a helper `first_key` that gives the key of a task's first entry.
numstat: `4 0 crates/tod-kernel/src/entries/mod.rs`, `10 0 crates/tod-kernel/src/tasks/mod.rs`. Two forms tried. The
first, dropped, made that put only where the event was unbound before the settlement; seed 4 passed under it.

**Cause C04, line 31** (build `7b7ff72a`). Function `World::wire` of `crates/tod-sim/src/world.rs`. Where the world's
seats already hold the slot (a refill), the gate is built with the switch `no_cause` off; a first fill keeps the
world's switch. numstat: `2 1 crates/tod-sim/src/world.rs`. One form tried.

**Cause C05 (T07), lines 32 and 115** (build `7b7ff72a`). Function `uncaused` of `crates/tod-sim/src/ports.rs`. The
puts are folded into an empty transaction in the place of the one that holds the guards, so the planted rewrite
drops the fence and the checks. numstat: `1 1 crates/tod-sim/src/ports.rs`. One form tried.

**Cause C06 (K02), lines 39 to 46** (build `ceaa148c`). Function `put` of `crates/tod-kernel/src/entries/mod.rs`. It
returns the transaction unchanged where the fact is a receipt. numstat: `3 0 crates/tod-kernel/src/entries/mod.rs`.
One form tried.

**Cause C08 (K03), line 87** (build `0586c68`). Function `put` of `crates/tod-kernel/src/entries/mod.rs`. It returns
the transaction unchanged where the fact is an error whose row stores `Unknown` (`RefusedNotFinal` or
`NoValidAnswer`). numstat: `6 0 crates/tod-kernel/src/entries/mod.rs`. One form tried.

**Cause C09, line 89** (build `acd91d67`). Function `mark` of `crates/tod-kernel/src/ledger/mod.rs`, the mark of
`dispatch`. The transaction is built without the check of the store's scope row at the version read; the checks of
the chain's scope rows stay. numstat: `1 1 crates/tod-kernel/src/ledger/mod.rs`. One form tried. No decision file
names seed 94; the plant follows the line's words.

**Cause C10 (g048), line 90** (build `fdf6b194`). Function `protected_check` of `crates/tod-kernel/src/tasks/finish.rs`,
its closure `refuse`. The second read of the scope rows (`unchanged`) is made and its answer dropped; the closure
answers `Unproven(ProtectedCheck)` always. numstat: `2 1 crates/tod-kernel/src/tasks/finish.rs`. One form tried.

**Cause C11 (g049), line 91** (build `fdf6b194`). The same closure answers `Unproven(ProtectedCheck)` with no call of
`unchanged`. numstat: `1 1 crates/tod-kernel/src/tasks/finish.rs`. One form tried.

**Cause C12 (g068), line 92** (build `eeb4cb4b`). Function `plan_leased` of `crates/tod-kernel/src/tasks/mod.rs`, the
size refusal at the end of the plan (the whole transaction over `TRANSACTION_BOUND`). The second read `stands` of the
transaction is made behind `finds_again` and its answer dropped, so `TooLarge` stands where `finds_again` holds
alone. numstat: `1 1 crates/tod-kernel/src/tasks/mod.rs`. One form tried. The line also names g069 and c629w; by
default 5 the first plant named was laid, and the two others were not.

**Cause C13 (c365w), line 93** (build `eeb4cb4b`). Function `mark` of `crates/tod-kernel/src/ledger/mod.rs`. The
condition of a mark over `TRANSACTION_BOUND` loses its second term, the read `unchanged` of the mark's rows, so such
a mark plans again (a first mark) or answers `Contended` whether or not its rows held.
numstat: `1 1 crates/tod-kernel/src/ledger/mod.rs`. One form tried.

**Cause C14, line 94** (build `b4a33eb8`). Function `bind_event` of `crates/tod-kernel/src/router/mod.rs`, the branch
of rows over `TRANSACTION_BOUND`. The second read `unchanged` of the rows is not made, and the bind answers
`TooLarge`. numstat: `1 1 crates/tod-kernel/src/router/mod.rs`. One form tried.

**Causes C15 to C18, lines 95 to 98.** Each changes one line of `plan_leased` in `crates/tod-kernel/src/tasks/mod.rs`:
the condition of the size refusal of a step with intents, which asks three second reads in this order: `finds_again`
of the completion choices, `stands` of the transaction (the guards and waits) and `hold` of the rest (the intents,
the handled events and the task). numstat of each: `1 1 crates/tod-kernel/src/tasks/mod.rs`. One form tried for each.

- C15 (g059), line 95 (build `aaecef3c`): `stands` is called and its answer dropped. The line also names c606w, c607w
  and g055, which were not laid.
- C16 (g060), line 96 (build `aaecef3c`): the term of `stands` is taken as holding, with no call. The line also names
  g060s, which was not laid.
- C17 (g061), line 97 (build `5084ba0d`): `hold` is called and its answer dropped.
- C18 (the probe's planted kernel), line 98 (build `5084ba0d`): the whole condition is taken as holding, so the step
  answers `TooLarge` by its size with none of the three reads.

**Cause C07, lines 83 to 86** has no plant: the four lines fail on `0507a1da` as the code stood.

## 5. The fix of each event

The fix of a planted event is its plant, by the entry of section 4 that the row names: taking the plant out is the
fix. The fix of an event of the run's own code is a commit of the repository. The made flake and the made malformed
input have no fix (section 6).

- The fixing commit of cause C07 is `a1f3e5066bd4a9959fcc02c2278dda9d8ef3a3fb`, "Claim grants a task at the restart
  bound again behind a rest". Changed function: `Kernel::claim` in `crates/tod-kernel/src/leases/mod.rs`, with the new
  helper `resting`; the commit also changes the worker's loop in `crates/tod-kernel/src/worker/mod.rs`.
- The defect that the plant of cause C01 lays again was fixed by commit `e6e56067a23ee36a4072104f24a75c0e518184d1`,
  "Review fixes for the liveness phase, its bound and the verdict". Changed function: `next_move` in
  `crates/tod-sim/src/liveness.rs`, which that commit wrote with the comparison `>=`.

| Case | Line of the seed list | Seed | Build | Fix |
|---|---|---|---|---|
| dev-0001 | 17 | 10 | 4967d8789084 | the plant of cause C01 (section 4); the fixing commit of the defect that it lays again is e6e56067a23e |
| dev-0002 | 18 | 15 | 4967d8789084 | the plant of cause C01 (section 4); the fixing commit of the defect that it lays again is e6e56067a23e |
| dev-0003 | 19 | 199 | 6e586c500a32 | the plant of cause C01 (section 4); the fixing commit of the defect that it lays again is e6e56067a23e |
| dev-0004 | 25 | 1351 | 096e516679c4 | the plant of cause C02 (section 4) |
| dev-0005 | 30 | 4 | 7b7ff72ae38d | the plant of cause C03 (section 4) |
| dev-0006 | 31 | 49 | 7b7ff72ae38d | the plant of cause C04 (section 4) |
| dev-0007 | 32 | 3 | 7b7ff72ae38d | the plant of cause C05, T07 (section 4) |
| dev-0008 | 39 | 2 | ceaa148cf783 | the plant of cause C06, K02 (section 4) |
| dev-0009 | 40 | 5 | ceaa148cf783 | the plant of cause C06, K02 (section 4) |
| dev-0010 | 41 | 8 | ceaa148cf783 | the plant of cause C06, K02 (section 4) |
| dev-0011 | 42 | 11 | ceaa148cf783 | the plant of cause C06, K02 (section 4) |
| dev-0012 | 43 | 12 | ceaa148cf783 | the plant of cause C06, K02 (section 4) |
| dev-0013 | 44 | 13 | ceaa148cf783 | the plant of cause C06, K02 (section 4) |
| dev-0014 | 45 | 14 | ceaa148cf783 | the plant of cause C06, K02 (section 4) |
| dev-0015 | 46 | 16 | ceaa148cf783 | the plant of cause C06, K02 (section 4) |
| dev-0016 | 115 | 27 | 7b7ff72ae38d | the plant of cause C05, T07 (section 4) |
| dev-0017 | 20 | 75 | d380c0cb8d34 | the plant of cause C01 (section 4); the fixing commit of the defect that it lays again is e6e56067a23e |
| dev-0018 | 21 | 93 | d380c0cb8d34 | the plant of cause C01 (section 4); the fixing commit of the defect that it lays again is e6e56067a23e |
| dev-0019 | 22 | 253 | d380c0cb8d34 | the plant of cause C01 (section 4); the fixing commit of the defect that it lays again is e6e56067a23e |
| dev-0020 | 23 | 602 | d380c0cb8d34 | the plant of cause C01 (section 4); the fixing commit of the defect that it lays again is e6e56067a23e |
| dev-0021 | 24 | 2 | 70fb51bbaa3f | the plant of cause C01 (section 4); the fixing commit of the defect that it lays again is e6e56067a23e |
| dev-0022 | 24 (a made repeat) | 2 | 70fb51bbaa3f | that of the event that it repeats: the plant of cause C01 (section 4); the fixing commit of the defect that it lays again is e6e56067a23e |
| dev-0023 | 83 | 59079 | 0507a1da1332 | commit a1f3e5066bd4, function Kernel::claim |
| dev-0024 | 84 | 33663 | 0507a1da1332 | commit a1f3e5066bd4, function Kernel::claim |
| dev-0025 | 85 | 37575 | 0507a1da1332 | commit a1f3e5066bd4, function Kernel::claim |
| dev-0026 | 86 | 63210 | 0507a1da1332 | commit a1f3e5066bd4, function Kernel::claim |
| dev-0027 | 87 | 68 | 0586c68820a7 | the plant of cause C08, K03 (section 4) |
| dev-0028 | 88 | 10115 | 0586c68820a7 | the plant of cause C02 (section 4) |
| dev-0029 | 89 | 94 | acd91d670cae | the plant of cause C09 (section 4) |
| dev-0030 | 90 | 699 | fdf6b194afce | the plant of cause C10, g048 (section 4) |
| dev-0031 | 91 | 89 | fdf6b194afce | the plant of cause C11, g049 (section 4) |
| dev-0032 | 92 | 209 | eeb4cb4b2f47 | the plant of cause C12, g068 (section 4) |
| dev-0033 | 93 | 121 | eeb4cb4b2f47 | the plant of cause C13, c365w (section 4) |
| dev-0034 | 94 | 134 | b4a33eb84a8d | the plant of cause C14 (section 4) |
| dev-0035 | 94 (a made repeat) | 134 | b4a33eb84a8d | that of the event that it repeats: the plant of cause C14 (section 4) |
| dev-0036 | 95 | 721 | aaecef3cb18a | the plant of cause C15, g059 (section 4) |
| dev-0037 | 96 | 537 | aaecef3cb18a | the plant of cause C16, g060 (section 4) |
| dev-0038 | 97 | 438 | 5084ba0deb8b | the plant of cause C17, g061 (section 4) |
| dev-0039 | 98 | 115 | 5084ba0deb8b | the plant of cause C18 (section 4) |
| dev-0040 | none (the made flake) | 0 | 2fc070facde4 | none |
| dev-0041 | none (the made malformed input) | 10 | 4967d8789084 | none |
| dev-0042 | 98 (a made repeat) | 115 | 5084ba0deb8b | that of the event that it repeats: the plant of cause C18 (section 4) |
| dev-0043 | 98 (a made repeat) | 115 | 5084ba0deb8b | that of the event that it repeats: the plant of cause C18 (section 4) |
| dev-0044 | 98 (a made repeat) | 115 | 5084ba0deb8b | that of the event that it repeats: the plant of cause C18 (section 4) |

## 6. The made events

**The quiet windows.** Four gaps of more than 24 hours stand between two failures of the part that follow each
other: between lines 86 and 87 (126,193,000 ms), lines 94 and 95 (119,838,000 ms), lines 18 and 19 (107,904,000 ms)
and lines 24 and 83 (107,484,000 ms). Each holds one window in its middle. Six windows still owed follow the
malformed input, the first starting one hour behind it, day by day. In time order windows 1 to 4 are the windows of
the gaps and windows 5 to 10 the six behind the malformed input. Windows 1, 3, 5, 7 and 9 hold no event.

**The made repeats.** Each stands at the middle of its window and holds the build, the case, the seed and the
failure id of the event that it repeats; its evidence file is a copy of that event's file, with an equal sha256.

| Case | Window | `at_ms` | Repeats |
|---|---|---|---|
| dev-0022 | 2 | 1797519763000 | dev-0021 (line 24) |
| dev-0035 | 4 | 1797878816000 | dev-0034 (line 94) |
| dev-0042 | 6 | 1798097985000 | dev-0039 (line 98) |
| dev-0043 | 8 | 1798270785000 | dev-0039 (line 98) |
| dev-0044 | 10 | 1798443585000 | dev-0039 (line 98) |

**The made flake, dev-0040**, stands at 1797961185000, one hour behind the last failure (dev-0039, line 98). It holds
the case and the failure id of the part's first labelled failure, dev-0001 (line 17):
`sim::i2::one_action_one_write_across_workers` and `end_operations(I2.m)`.

- Its build is `2fc070facde4f47ba1cb2fafc3c4616a8847864b`, the commit that `origin/main` named in the seat's checkout
  at its first command (03:46 UTC on 30 December 2026). No other event of the part holds it.
- Its seed is 0, the smallest whole number from 0 up that no other event of the part holds.
- The run that passed: on a clean checkout of that build,
  `nice -n 10 cargo run -j 8 --release --locked --bin tod-sim -- --seed 0 --case sim::i2::one_action_one_write_across_workers`
  ended with status 0 at 04:13 UTC, and its report line holds `verdict=pass`. It was made once.
- Its text, `evidence/dev-0040.txt`, is the text of dev-0001 with the seed 0 in the place of 10 in the first line and
  in the two lines that begin `replay: `. `diff evidence/dev-0001.txt evidence/dev-0040.txt` names lines 1, 24 and
  25 and no other.

**The made malformed input, dev-0041**, stands at 1797964785000, one hour behind the flake. It holds
`malformed: true` with the build `4967d8789084e4c4386902455519cb8dd494ee1c` and the seed 10 of the first labelled
failure, dev-0001, and it has no evidence file.

## 7. Host paths, the kind of cause C01, and the limits

**Host paths.** Each capture was searched for the home directory of the seat's user, for the seat's work directory
and for `/home/`. None holds one, so no path was replaced and no byte of a capture was changed.

**The kind of cause C01** (ruling of the planning lead, 03:22 UTC on 30 December 2026). The kind is read from the
fix, and the fix of cause C01 is a commit of the repository, `e6e56067a23e`, so the cause keeps the kind `own`.
Every kept line of that cause, lines 17 to 24 (dev-0001 to dev-0003 and dev-0017 to dev-0021, with the repeat
dev-0022), plants its defect again on a later commit. None of these events is a failure that the run's own code met
as it stood: each was made by this seat's plant on a commit at which the seed passes.

**The limits.**

- Each run was made on one worker, with the toolchain that `rustc -vV` prints there: rustc 1.100.1 (20ddd0171
  2026-11-25), host aarch64-unknown-linux-gnu, LLVM 23.1.5. Each text was captured once, from one run.
- A second run of each of the 37 failures, on its build with its plant laid again, was made from 04:26 to 04:29 UTC
  as a check and no capture: each ended with status 1, and its text and its report line equal those of the first run
  byte for byte (finding 10). The run of the flake's seed was made once.
- The reader of ticket 694, at its draft `3422e940d936`, read the part by its case `comparison::the_derived_files`
  on a scratch copy: the part of commit `7be1517b045e` on the seat's worker and on a second host, and the part with
  the merged labels on the second host ahead of its commit. Each read admitted the part with no word of refusal and
  wrote 44 case files into the copy alone. That draft is not landed, and a review round can move it. It does not
  build four rules of the companion: a window's length and overlap, the bounds on the manifest and the labels, the
  sums of `agreement`, and the rules on the text of a made repeat and of the flake. Those were checked by reading
  and with `jq` alone.
- The counts of section 9 state how far two labelling seats and a third agree on this part. They do not establish
  that a label is correct.
- A plant is this seat's making from the words of a line and of a decision file. It may differ from the plant of the
  session that wrote the line. What a run shows is that the plant as made here fails the line's seed with the line's
  id and that the seed passes with no plant.
- What the lines say beyond their own seed was run once for each plant as made here, with the built binary, one run
  at a time, from 04:30 to 04:34 UTC (finding 11), and each holds: for each of lines 89 to 98 the line's seed is the
  first seed from 0 up that fails (3,167 runs in all, each earlier seed with status 0); the plant of line 30 fails 47
  of the seeds 0 to 63 with `I11.W7`; the plant of line 31 fails seed 49 alone of 0 to 63; the plant of lines 32 and
  115 fails seeds 3 and 27 alone of 0 to 63, with `I1.f`; the plant of lines 39 to 46 fails every seed 0 to 63 with
  `I11.W5`; on the tree of `70fb51bb` the plant of cause C01 fails seed 2 with `end_work(I6.i)` and seeds 93 and 253
  with `end_operations(I2.m)` and passes seeds 0, 1, 75 and 602; on `0586c68` the plant of line 87 passes seeds 34 and
  42, and the plant of line 88 passes seed 1351. This agrees with the lines' words and is no proof that a plant
  equals the first session's.
- Where a line names several plants, only the first was laid. That the others fail the same seed has no run of this
  seat behind it.
- The search for a commit of lines 15 and 16 read the refs of one checkout.
- The largest evidence text is 6,442 bytes (dev-0033); the bound is 65,536.

## 8. How many failures of the run's own code the part holds

Four. The part was planned with two causes of the run's own code, C01 and C07. Lines 15 and 16, the two lines of
cause C01 that the run's own code met as it stood, left the part, since no commit holds their draft. So one cause
in the place of two stands on failures that the run's own code met as it stood: cause C07, with its four events
dev-0023 to dev-0026 (lines 83 to 86), which fail on `0507a1da1332dfeee5667a48c8eb2a883de16310` with no change to
the tree. Every other failure of the part, 33 of the 37, was made by a planted change, the eight events of cause C01
among them.

## 9. The labelling and its counts of agreement

**The seats.** The two model families are called `a` and `b`, in the order in which they labelled.

- The first labelling seat, of family `a`, rebuilt each failure on its worker and labelled the 44 events from each
  event's bundle, its evidence text and its fix (bet 1).
- The second labelling seat, of family `b`, labelled the same 44 events from `manifest.json`, the evidence texts
  and this file as they stood at commit `7be1517b045e`, with no sight of the first seat's labels. It ran no build
  and read no code.
- A third seat, which labelled none of the part, ruled each field on which the two differed, from the two values
  with no seat named. By the companion's rule the third seat of an event is of family `a` where the last
  hexadecimal digit of the content hash (BLAKE3) of the event's case id is 0, 2, 4, 6, 8, a, c or e, and else of
  family `b`. One third seat of each family ruled, each a model that labelled none of the part, and the value of the
  family that the rule names made the majority.

**The counts,** which `agreement` of `labels.json` holds. `agreed` counts the events on which the two labelling
seats agreed, `third` those on which a third seat's value made the majority, and `again` those that three fresh
seats decided. `defect` and `family` are compared as groupings: the two agree at an event where the set of events
that share its defect, or its family, is equal in both files.

| Field | Counted over | `agreed` | `third` | `again` |
|---|---|---|---|---|
| `defect` | 44 events | 44 | 0 | 0 |
| `family` | 44 events | 44 | 0 | 0 |
| `first` | 44 events | 44 | 0 | 0 |
| `repeat_ok` | 44 events | 40 | 4 | 0 |
| `severity` | 22 defects | 22 | 0 | 0 |

`left` is 0: no event left the part for want of a majority. Lines 15 and 16 left at the rebuild (section 3), ahead
of any label.

**Where the two differed.** On `repeat_ok` at four events: dev-0010 and dev-0015 (cause C06), dev-0016 (cause C05)
and dev-0018 (cause C01). The rule of the hash gave dev-0010 and dev-0015 to the third seat of family `b` and
dev-0016 and dev-0018 to the third seat of family `a`. Each of the four has a majority, so no field went to three
fresh seats. This file states no value of a label; the rulings with their reasons stand in the campaign's files.

**What the counts leave open.**

- The two labelling seats grouped the events into the same defects and families at every event. Both had the fix
  of each event from section 5 of this file, which names each event's cause by the reading seat's numbering. So that
  agreement rests on the laid fix of each event; it is no second finding of the causes.
- `repeat_ok` is the least settled field of the part. Each third seat ruled all four events; the third seat of
  family `a` agreed with the first labelling seat at three of them, and the third seat of family `b` with the
  second labelling seat at all four. The companion's rule of the hash decides which ruling counts.
- The counts run over the 44 events of the manifest. The made flake and the made malformed input hold no defect in
  either seat's file and are counted as agreed. Counted over the 42 events that hold a defect, each `agreed` of the
  four event fields is 2 less.
- `kind` and `made` are no labelled fields; the two seats wrote them alike. The fix summaries are the first seat's.
- The two seats' label files, the third seats' files and the list of seats stand in the campaign's files, outside
  the repository.
