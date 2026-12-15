# Property catalog: tod serve for the first deployment

This catalog lists the properties that `tod serve`, `tod load` and `tod drill` rest on and must hold, so that the implementation and the tests of the nine pull requests (PR1 to PR8, where PR7 lands as PR7a and PR7b) reuse one set of checks. It is a companion of the specification's issue. Rule ids (R1 to R27) and decision ids (D1 to D17) are the specification's.

A record has one of two statuses.

- An **implemented claim** was read in the code and is a claim under test. Its existing check is marked `read` where a reader read the test assert the claim and `unaudited` otherwise. The readers built and ran nothing in the repository.
- A **proposed obligation** is a design statement for code that does not exist yet, with a legal witness and its smallest falsifier. It is no fact and no proof.

Claims were read at the default branch's commit `e895eac`. Claims about #82's worker were read at `39610c3` on its pull request, which landed in the default branch on 15 December 2026, and say so. A "research build outside the repository" is a sketch that was built and run outside this repository; it is evidence of shape alone.

Check semantics: **always** (holds at every observation while the named faults are active), **always-or-unreached** (holds wherever the state is reached, and a run may never reach it), **sometimes** (at least one run of the check shows it), **reachable** (a test must reach the named state), **unreachable** (the named state or branch is never entered).

Id prefixes: `EK-` the kernel's claim, pause, alerts and worker; `EI-` from a durable append to a finished run; `EE-` effects, waits, predicates and benches; `CL-` PR1; `SV-` PR2; `LS-` the listener and `GT-` the listener's gate (PR3, PR4); `EP-` the endpoints (PR5); `LD-` the loads (PR6); `DR-` the drills (PR7a, PR7b); `JN-` the join (PR8). Ids are stable: a gap marks a record merged or left out, and the last section lists each.

Names: "the listener's gate" is the new gate (the kernel already has a read gate); "the managed front" is the platform's private API that verifies each caller ahead of the host; "the reader of referenced values" resolves the listener's key, its certificate and the trust anchor at start; "the store's pause" is the pause on the store's own scope row; "the fixed run" is the host's own pair of requests; "the step function" is the one place a command steps a worker; "the root" is the working directory of `tod serve`. A kill is `SIGKILL` of a child process at a named stop point.

## Surfaces

| Surface | Classification | Records | Pull requests |
|---|---|---|---|
| `claim`, `renew` and the step's lease check | mixed: implemented, PR1 adds two refusals and a count | EK-3, EK-7, CL-1 to CL-12 | PR1, PR2 |
| The store's pause and its writers | implemented; PR1 adds `claim` as a reader | EK-12 | PR1, PR2, PR5 |
| The claimable index, alerts, `status`, `cancel_task` | mixed | EK-16, EK-18, CL-13 | PR1, PR2, PR5, PR7a |
| The stored form of `Task` | mixed: pinned, PR1 adds one field | CL-14 | PR1, PR8 |
| #82's worker: the seek and the take-in | implemented, read on #82's pull request; PR1 adds one case | EK-20, EI-15, CL-16 | PR1, PR2 |
| The spool and the kernel's intake | implemented | EI-1, EI-2, EI-8, EI-9 | PR2, PR5, PR7a |
| The record store's commit and the blob store's put under a kill | implemented | EI-21, EI-23 | PR2 |
| The effect ledger and the file destination | mixed: implemented, PR7b adds a hooked form | EE-4, EE-10, DR-9 | PR2, PR5, PR7b |
| The measure benches and the operator's lines | implemented | EE-20, EE-24 | PR5, PR6, PR7a |
| The arguments, the layout, the set-up, the registration | proposed | SV-02, SV-05, SV-10 | PR2, PR8 |
| The shadow wiring and the fixed run | proposed | SV-14, SV-16 | PR2, PR3, PR4 |
| The step function and the loop | proposed | SV-19, SV-21, SV-22, SV-23 | PR2, PR5, PR6 |
| The health file and the start | proposed | SV-25, SV-27 | PR2, PR3, PR4 |
| The host's clock and entropy; recovery | proposed | SV-28, SV-30 | PR2, PR5 |
| The TLS listener | proposed | LS-1, LS-3, LS-6, LS-7, LS-9 | PR3 |
| The listener's gate | proposed | GT-2, GT-3, GT-5, GT-6, GT-8 | PR3, PR4 |
| The reader of referenced values | proposed | LS-10 | PR4 |
| The four endpoints | proposed | EP-1 to EP-14 | PR5 |
| `tod load` | proposed | LD-3, LD-4, LD-5 | PR6 |
| `tod drill` | proposed | DR-1 to DR-9 | PR7a, PR7b |
| The join: the word `serve`, the connections writer, the end of in-place shape changes | proposed | JN-2, JN-3, JN-4 | PR8 |
| The managed front, its balancer and its IAM policies | trivial for the repository: the deployment's stack builds them; what the host assumes of them stands under the open questions | CQ-1 to CQ-5, CQ-16 | PR4, PR8 |
| `--secret` | trivial: accepted and never resolved | SV-02 | PR2 |
| The Quint model and the formal subjects | trivial: they state no pause and no count, and none of their files changes | none | PR1 |

## Implemented claims

Paths in this catalog are from `crates/` at `e895eac` (`tod-kernel/src/leases/mod.rs` is `crates/tod-kernel/src/leases/mod.rs`); a path that starts with `docs/` is from the repository's root. "(#82)" marks a path on #82's pull request at `39610c3`. "Sealed `invariants.rs`" is `tod-core/tests/invariants.rs`, one of the two sealed test files.

### EK-3 `a-lease-is-live-by-the-stores-clock`
- Kind: safety. Status: implemented claim.
- Rule: A lease is live while the record store's clock reads at or before its expiry; another worker's claim reads `LeaseHeld` until then and is granted from one millisecond past it.
- Check (always): at store time `expiry` a rival reads `LeaseHeld`; at `expiry + 1` it is granted, under skewed worker clocks.
- Faults and state: clock skew; a dead holder. A host clock stepped back between a kill and the next start is held by no named case: the store's time is the greatest of the host clock, the handle's last reading and the stored mark (`tod-store-sqlite/src/lib.rs:544-559`), and the store's own cases are unaudited. One of them was read since, for EI-21: after each kill it reads the stored mark through a handle whose host clock stands below every reading of the writer.
- Evidence: `tod-kernel/src/leases/mod.rs:33-41`; `tod-store-sqlite/src/lib.rs:544-559`.
- Existing check: `expiry_judged_by_store_clock` (sealed `invariants.rs:6273`) read.
- Serves: R10; PR1, PR2, PR7b.

### EK-7 `a-steps-lease-is-its-token-alone`
- Kind: safety. Status: implemented claim.
- Rule: `commit_step` and every other fenced verb judge a lease by the stored fencing token and the store's fence alone, with no clock read. A step under a lease whose expiry passed, with no later grant, commits. A lease whose token a takeover or a cancel raised answers `LeaseLost` and writes nothing, so a stale holder's late step changes no record.
- Check (always): after a takeover, `commit_step`, `register_wait`, `request_effect` and `dispatch` under the first holder's lease each answer `LeaseLost`, through the old and through the new holder's handle, and the snapshot of every record and store version is equal; the new holder's step past its own expiry commits.
- Faults and state: a takeover ahead of the stale calls, before and after the new holder's first step; skewed worker clocks. The read case plants no takeover between a step's read and its commit. Two processes over one root are the one way this increment reaches a stale holder (CQ-17).
- Evidence: `tod-kernel/src/leases/mod.rs:93-119`; `tod-kernel/src/tasks/mod.rs:125-161`.
- Existing check: `stale_fence_refused` (sealed `invariants.rs:6015`) read.
- Serves: R10; PR1, PR2.

### EK-12 `a-pause-changes-no-other-verb`
- Kind: safety. Status: implemented claim.
- Rule: The store's pause is `paused_at` of the scope row at `ScopeId::STORE`; a row of another shape answers `Unavailable` to every reader, and a repeated `pause` or `resume` of the operator writes nothing. A creating `bind` and a dispatch mark write nothing under the pause and check its row in their commit; every other verb but `publish_denial` behaves as on an open store, `claim` among them today.
- Check (always): one script of verbs on an open and on a paused store gives equal answers and equal counts of scope-row reads; a pause planted inside `bind` creates no task; a reader given a misshapen row answers `Unavailable` and writes nothing.
- Faults and state: a peer's pause between a verb's read and its commit; the row absent, resumed and forged.
- Evidence: `tod-kernel/src/gate/mod.rs:337-345`; `tod-kernel/src/router/mod.rs:37-54`; `tod/src/operator.rs:143-193`.
- Existing check: `a_pause_changes_no_other_verb` (`tod-kernel/tests/acceptance_p8_alerts.rs:1501`) read.
- Serves: R8, R19; PR1, PR2, PR5.

### EK-16 `status-reads-and-the-command-records-first`
- Kind: safety. Status: implemented claim.
- Rule: `raise_alerts` records one note for each onset and nothing on a second call inside one episode. `Kernel::status` lists the pause and each standing alert with `recorded` and commits nothing; the command `tod status` raises first.
- Check (always): two raises inside one episode leave one note; the commit count is equal across `Kernel::status`.
- Faults and state: a clock past a staleness bound; a pending event older than 60,000 ms.
- Evidence: `tod-kernel/src/operator/mod.rs:63-137`; `tod-kernel/src/operator/status.rs:125-171`.
- Existing check: `status_commits_nothing` (`tod-kernel/tests/acceptance_p8_status.rs:631`) unaudited.
- Serves: R9, R19, R20; PR1, PR2, PR5, PR7a.

### EK-18 `a-cancel-leaves-the-claimable-index`
- Kind: safety. Status: implemented claim.
- Rule: `cancel_task` needs no lease: one put sets `Cancelled` and raises the token, so the task leaves the claimable index; its open waits are cancelled in further commits. A repeat answers `Ok(())` and finishes a walk that stopped.
- Check (always): after the cancel no due page lists the task, its token is higher and none of its waits reads `Open`.
- Faults and state: a parked task with an open wait; a cancel around a claim or a step.
- Evidence: `tod-kernel/src/tasks/mod.rs:576-634`.
- Existing check: the cancel legs of `first_settlement_wins` (sealed `invariants.rs:3022`) read.
- Serves: R9, R19, R20; PR1, PR5, PR7a.

### EK-20 `a-seek-reads-behind-a-full-page-of-refused-claims`
- Kind: liveness. Status: implemented claim.
- Rule: A seeking pass of #82's worker claims one page of due tasks in order: a grant ends it `Claimed`, `Unavailable` ends it `Idle`, any other error goes to the next id. Behind F full pages of refused claims an eligible task is granted on pass F + 1.
- Check (always): passes 1 to F return `Idle` and pass F + 1 returns `Claimed`, with each page shown full and refused.
- Faults and state: a page of unclaimable tasks ahead; a grant, a short page or a failed read restarts the seek.
- Evidence: `tod-kernel/src/worker/mod.rs:257-289` (#82).
- Existing check: `seeking_passes_claim_behind_a_full_page_of_refused_claims` (`tod-kernel/tests/acceptance_p5_loop.rs:2299` (#82)) read.
- Serves: R9; PR1, PR2.

### EI-1 `append-durable-at-return`
- Kind: safety. Status: implemented claim.
- Rule: When the spool's `append` returns a position, the delivery stands in a synced commit at that position and stays readable until an acknowledgement at or past it commits.
- Check (always): after a kill and a reopen, a read holds the arrival at the position the producer reported, or the acknowledged position is at or past it.
- Faults and state: `SIGKILL` at the append's return. A kill inside the call and a power cut are outside every named test of the spool (CQ-12).
- Evidence: `tod-intake-spool/src/lib.rs:579-626`; `docs/decisions/67-the-hand-over-is-a-durable-spool-behind-the-pull-port.md`.
- Existing check: `append_is_durable_before_it_returns` (`tod-intake-spool/tests/acceptance.rs:517`) read; `ack_is_old_or_new_and_releases_nothing_early` (same file, `:599`) read: it kills at an acknowledgement's return, after which no delivery stands at or below the acknowledged position.
- Serves: R10, R18; PR5.

### EI-2 `append-refusal-stores-nothing`
- Kind: safety. Status: implemented claim.
- Rule: Every answer of `append` but `Ok` and `OutcomeUnknown` stores nothing: `Refused` for a payload over 1,048,576 bytes or a source past its 1,048,576 positions, `Unavailable` for a busy lock, the size budget, damage and a failed handle. A handle that met an engine error stays failed for its life.
- Check (always): the source's last position is equal across such an answer; every later call on a failed handle answers `Unavailable` while a second handle still writes.
- Faults and state: a held write lock; a lowered size budget; an injected engine error.
- Evidence: `tod-intake-spool/src/lib.rs:563-626`, `:170-193`.
- Existing check: `refusals_change_nothing` (`tod-intake-spool/tests/acceptance.rs:909`) unaudited.
- Serves: R18; PR2, PR5.

### EI-8 `one-event-for-a-delivery-key`
- Kind: safety. Status: implemented claim.
- Rule: For each source and delivery key the record store holds at most one event over its whole life; a repeat is consumed as a duplicate, its payload is compared with nothing, and the first stored body and kind stand.
- Check (always): no snapshot holds two events of one delivery id; (sometimes) a repeat falls in the first delivery's chunk and in a later one.
- Faults and state: a kill between a chunk's commit and its acknowledgement; two takers of one source.
- Evidence: `tod-kernel/src/intake/mod.rs:137-154`, `:213-222`.
- Existing check: `Oracle::judge` at every cut of `kill_at_each_cut_of_the_hand_over` (`tod/tests/p2/shared.rs:486`) read.
- Serves: R10, R18; PR5.

### EI-9 `chunk-commits-events-with-the-cursor-then-acknowledges`
- Kind: safety. Status: implemented claim.
- Rule: A chunk's payloads are put before its commit, its events and the cursor's position land in one commit, and the spool is acknowledged only through a stored position. After a kill at any cut a fresh kernel with usable handles takes in every reported delivery, also under a pause.
- Check (always): `i1_a` and `i1_b` over a snapshot of the store and the spool with premises counted, each stored event's payload read back equal to the first delivery's of its key, and `end_intake` at quiescence after each recovery.
- Faults and state: a kill after the read, each payload put, the commit and the acknowledgement. A kill inside a commit or a put is EI-21's and EI-23's.
- Evidence: `tod-kernel/src/intake/mod.rs:45-107`, `:157-209`.
- Existing check: `kill_at_each_cut_of_the_hand_over` (`tod/tests/p2/cuts.rs:454`) read.
- Serves: R10; PR2, PR7a.

### EI-15 `bind-makes-one-task-and-nothing-under-a-pause`
- Kind: safety. Status: implemented claim.
- Rule: `bind` of an event with no task and no correlation id commits one `Pending` task and the event's `task` in one commit, and a second `bind` returns that task. The worker's take-in binds each pending event once, and under the store's pause it binds none.
- Check (always): at most one task is created for an event; no task is put under a pause; (sometimes) an event left pending by a pause is bound after the resume.
- Faults and state: a kill before and after `bind`; a pause ahead of the take-in.
- Evidence: `tod-kernel/src/router/mod.rs:24-68`; `tod-kernel/src/worker/inbox.rs:16-59` (#82).
- Existing check: `take_in_binds_and_settles_what_was_left_pending` (`tod-kernel/tests/acceptance_p5_loop.rs:1502` (#82)) read, in memory.
- Serves: R8, R10; PR2.

### EI-21 `record-commit-whole-or-absent-and-quarantine-sticks`
- Kind: safety. Status: implemented claim.
- Rule: Each commit of the record store is one transaction of its engine at `synchronous=FULL`, whole or absent after a kill at any instant of the call. A handle whose commit met an engine error other than a busy start, or whose read met damage, holds its fault for its life: `fault()` names it, every later commit answers `Unavailable`, and reads still answer.
- Check (always): after `SIGKILL` at each of three sites of a commit (inside the engine's commit hook, at its log hook, and behind the commit's return) a store opened with no create equals the model, without the commit in flight at the first site and with it at the other two, and equals it again at a second open. After a first fault every commit on the handle answers `Unavailable`.
- Faults and state: `SIGKILL` at three sites of each of 4 to 8 planned commits; an injected engine error; a full disk. A busy start answers `Unavailable` with no fault.
- Evidence: `tod-store-sqlite/src/lib.rs:5-15`; `tod-store-sqlite/src/store.rs:232-240`, `:296-345`.
- Existing check: `kills_at_three_sites` (`tod-store-sqlite/tests/acceptance.rs:435`, its body at `tod-store-sqlite/tests/acceptance/steps.rs:709`) read: it holds the kill; `quarantines_failed_writer` (`:423`) unaudited.
- Serves: R6, R10; PR2.

### EI-23 `blob-store-is-full-durability-with-its-own-quarantine`
- Kind: safety. Status: implemented claim.
- Rule: The blob store is made with full durability, and `open` refuses another mode. A put stores the payload and its hash in one commit, whole or absent after a kill at any instant of the call, and a payload whose put returned reads back. A quarantined handle answers `Unavailable` for every put, still answers `get`, and names its first error through `fault()`.
- Check (always): after `SIGKILL` at each of three sites of a put (inside the engine's commit hook, at its log hook, and behind the put's return), for a payload of some hundred bytes and for one of 1 MiB that spilled into the log, a reopened store reads every earlier acknowledged payload whole, reads the killed one as absent at the first site and whole at the other two, and takes the same put again. After a first fault every put answers `Unavailable`.
- Faults and state: `SIGKILL` at three sites of a put; a kill during a compartment's first build; a refused commit; a full file.
- Evidence: `tod/src/stores.rs:97`, `:114-117`; `tod-blob-fs/src/lib.rs:13-14`, `:126-135`, `:255-260`.
- Existing check: `a_kill_leaves_a_payload_whole_or_absent` (`tod-blob-fs/tests/acceptance.rs:1054`) read: it holds the kill; `quarantine_after_a_refused_commit` (`:2592`) read in part; `leftovers_of_a_killed_building_stay` (`:2265`) unaudited.
- Serves: R6, R10; PR2.

### EE-4 `dispatched-is-looked-up-before-any-resend`
- Kind: safety. Status: implemented claim.
- Rule: A first send commits the operation `Dispatched` before the one `deliver` call, and a later `dispatch` looks the write up before any resend. A `deliver` with no clear answer stores `Unknown`; each later `dispatch` then answers `Err(OutcomeUnknown)` with no port call, and `reconcile` confirms by `lookup` alone.
- Check (always): the successor's call log for the operation holds `lookup` alone and the row ends `Confirmed` with the held receipt; after `Unknown` a second dispatch adds no `deliver`.
- Faults and state: the holder killed after the accepted write; an accepted write whose answer is lost.
- Evidence: `tod-kernel/src/ledger/mod.rs:227-305`, `:369-456`.
- Existing check: `uncertain_write` (`tod/tests/publisher.rs:482-651`) read; no process dies in it.
- Serves: R10, R20; PR7b.

### EE-10 `file-line-is-ascii-hex-and-synced`
- Kind: safety. Status: implemented claim.
- Rule: One held write is one ASCII line `{"key","destination","payload","payload_hash","receipt"}` with hexadecimal values, synced before its receipt returns. `open` takes an existing regular file, an empty one included, and makes, truncates and repairs nothing; a file whose last byte is no line end takes no further line.
- Check (always): the file's bytes equal the pinned line and are equal across `open`; over a partial last line a new `deliver` answers `Unavailable`.
- Faults and state: a failed sync; an absent file; a kill inside an append, which no run of the service reaches.
- Evidence: `tod-destination-file/src/lib.rs:102-125`, `:186-263`.
- Existing check: `tod-destination-file/tests/conformance.rs:228`, `:261`, `:590` read.
- Serves: R2, R17, R19; PR2, PR5, PR7b.

### EE-20 `burst-reading-is-checked`
- Kind: safety. Status: implemented claim.
- Rule: Each bench returns a reading only after its checks, and its line function takes whole counts and a finite value above zero alone: the burst bench (`burst_intake`, `oldest_pending_age`), the recovery bench (`recovery_throughput` over 384 items) and the footprint (`hot_bytes`, `bytes_per_event` over the whole mix).
- Check (always): each line function refuses a short count, a prefix of its workload and a value that is not finite.
- Faults and state: none.
- Evidence: `tod/src/burst.rs:526-535`; `tod/src/lib.rs:59-81`, `:89-102`.
- Existing check: `tod/tests/burst.rs:645`, `tod/tests/recovery.rs:62`, `tod/tests/mix.rs:296`, unaudited.
- Serves: R21, R24; PR6.

### EE-24 `operator-lines-and-statuses`
- Kind: safety. Status: implemented claim.
- Rule: A command exits 0 where it ran, 1 with one line `tod <word>: <fixed reason>` on standard error where it failed, and 2 with the usage line on standard error and nothing on standard output. No line holds a path, a payload byte or engine text.
- Check (always): the status and both streams' bytes for each command line.
- Faults and state: a wrong word; stores that do not open.
- Evidence: `tod/src/operator.rs:13-20`, `:62-77`; `tod/src/cli.rs:39`.
- Existing check: `usage_errors_print_nothing` (`tod/tests/acceptance_p8.rs:2010`) read; it pins the usage line's bytes.
- Serves: R1, R19, R20, R21; PR5, PR6, PR7a.

## Proposed obligations

Each record is a design statement for code that does not exist yet. A case named "case n" is a row of the table in the next section.

**PR1: `claim` honors the store's pause and bounds a task's restarts**

### CL-1 `paused-store-refuses-every-claim`
- Kind: safety. Status: proposed obligation.
- Rule: While the store's own scope row holds a pause time, `claim` answers `Paused` for every task id, ahead of every other answer, after one read of that row, with no clock read and no commit. A failed read of the row, or a row out of the store's shape, answers `Unavailable`; `claim` reads no scope of the task's chain.
- Check (always): under a pause, claims of a pending task, a done task and an unknown id each answer `Paused` with an equal snapshot, one read of the store's row, no read of the store's clock and no commit; a failed read and a row with a publish grant each answer `Unavailable`; with the task's own scope paused the claim is granted (cases 1, 4, 5).
- Faults and state: the store's pause; a failed read; a misshapen row; a pause on the task's own scope.
- Witness: after a resume the three claims answer a lease, `IllegalTransition` and `NotFound`. Falsifier: the pause read behind the task; a failed read taken as an absent row.
- Existing check: `over_cap_is_refused_and_puts_no_hold` moves: its helper claims while a forged store row stands.
- Serves: R8, D2; PR1.

### CL-2 `grant-commit-checks-the-store-row`
- Kind: safety. Status: proposed obligation.
- Rule: The commit that grants a lease checks the store's row at the version read, or as absent, beside the task's put. A pause that commits inside the call fails the commit and the call answers `Paused`; a row that changed and holds no pause grants on the next attempt.
- Check (always): a granted claim commits one check and one put; with a peer's pause planted ahead of the first commit the answer is `Paused` and the task row is equal (cases 2, 3). No case plants a pause and a resume together: the kernel's attempt loop reads again after a conflict, the store's row has two writers, `pause` and `resume`, and the whole cost of the other form is one refused claim, so the sentence stands in PR1's decision file alone.
- Faults and state: a peer's commit of the store's row inside the call, on a row never stored and on one stored.
- Witness: a pause that commits behind the grant leaves the lease standing. Falsifier: a commit with no check of the row.
- Serves: R8, D2; PR1.

### CL-4 `held-lease-finishes-under-a-pause`
- Kind: safety. Status: proposed obligation.
- Rule: `renew` and `commit_step` read no pause, so a lease granted before a pause renews and commits its steps under it. A step judges its lease by the token and the fence alone, so it also commits under an expired lease that nobody took.
- Check (always): claim, pause, a renewal is granted, a finishing step commits and the task is `Done`; the read table counts one read of the store's row for each claim and none for every other verb (case 6).
- Faults and state: a pause committed behind a grant; an expired lease with a current token.
- Witness: both verbs as they stand (`tod-kernel/src/leases/mod.rs:59-119`). Falsifier: `renew` reads the pause.
- Existing check: `a_pause_changes_no_other_verb` moves: its three claims and its read table (EK-12).
- Serves: R8, R9, D2; PR1.

### CL-6 `count-moves-on-grant-and-step-alone`
- Kind: safety. Status: proposed obligation.
- Rule: `Task` holds `grants_since_step`: a new task holds 0, a granted claim writes the count plus one, a committed step writes 0, and every other put of a task row (a renewal, an effect request, a read mark, a settlement, a cancel) carries the count it read. The fencing token is no input to the bound.
- Check (always): after n grants the row holds n and after a step 0; a renewal, an effect request and a read mark at 7 leave 7; over 24 cycles of claim, parking step and timeout settlement every claim is granted (cases 8, 9, 10; the read mark is a third put of case 10).
- Faults and state: lease expiries with no step between them.
- Witness: today a grant is one put that changes the state, the holder, the expiry and the token alone (`tod-kernel/src/leases/mod.rs:42-53`). Falsifier: a step that does not set the count back; a renewal that does; the bound judged from the token.
- Existing check: `wake_context_projects_task_record` (`tod-kernel/tests/acceptance_p3.rs:1526`) moves: the count differs across a takeover.
- Serves: R9, D2; PR1.

### CL-8 `ninth-claim-is-refused`
- Kind: safety. Status: proposed obligation.
- Rule: A task takes at most 8 grants with no committed step between them, and the claim that would be the ninth answers `RestartBound` (count at or above the bound). A refusal writes no task row, so the task stays in the claimable index until an operator's cancel or a committed step under the last grant's token.
- Check (always): eight claims with the lease expired between them are granted and the ninth answers `RestartBound`; after three refusals the row and its version are equal and `next_work` still lists the task (case 7).
- Faults and state: eight lease expiries with no step.
- Witness: the eighth grant. Falsifier: a refusal at 9 in the place of 8; a refusal that moves the task out of the index.
- Serves: R9, D2; PR1.

### CL-9 `answer-order-of-claim`
- Kind: safety. Status: proposed obligation.
- Rule: `claim` answers the first that holds: the store's row (`Paused`, or `Unavailable`), an absent task `NotFound`, a done or cancelled task `IllegalTransition`, half a lease `NotLeased`, the clock read, another worker's live lease `LeaseHeld`, a count at or above the bound `RestartBound`, then the two `OutOfRange` checks. PR1 names both new errors in #82's relay, which sorts every error with no wildcard arm, and in the step's `is_refusal`; the seek already moves past each to its next task, and the simulation rig's classifier sorts both as refused.
- Check (always): at a count of 8 under a live lease another worker reads `LeaseHeld` and no note is written, while the holder's own claim reads `RestartBound`; a cancelled task at the bound reads `IllegalTransition` (cases 11, 13).
- Faults and state: two causes planted at once.
- Witness: today's order, with nothing written by a refusal (`tod-kernel/src/leases/mod.rs:31-47`). Falsifier: the bound answered ahead of `LeaseHeld`.
- Existing check: the rig's `CLAIM_CALLS` and `every_other_error_takes_the_wildcard_arm` (`tod-sim/src/roles/mod.rs:614`, `:1440`) move; #82's relay and `is_refusal` (`tod-kernel/src/tasks/mod.rs:41`) gain both errors.
- Serves: R8, R9, R23, D2; PR1.

### CL-11 `one-note-for-one-stand`
- Kind: safety. Status: proposed obligation.
- Rule: For one stand at the bound (one task at one token) one note is written, by the first claim that answers `RestartBound`, under a check of the task's version, so a step that commits inside that call wins and no note stands. Where the note's blob put, lookup or commit fails, the claim answers `Unavailable` (or `OutOfRange`, `Contended`) and grants nothing.
- Check (always): the first refusal adds one note and one blob put and two later refusals attempt no commit; with a step planted ahead of the note's commit the claim is granted; with the blob store failing no note stands (cases 7, 12).
- Faults and state: a step inside the refusing call; a failing blob store.
- Witness: the budget alert is written once the same way (`tod-kernel/src/spend/mod.rs:95-118`). Falsifier: a note at every refused claim.
- Serves: R9, D2; PR1.

### CL-12 `alert-identity-and-body`
- Kind: safety. Status: proposed obligation.
- Rule: The alert's kind is `RestartBound`, code 5, text `tod alert v1: restart bound`. Its id is minted from the task's creation time and a digest over the version byte, the code, the task's key and the token, so a later stand has another id; the note stands in the task's scope and compartment with its text's blob stored first.
- Check (always): the core's unit case pins the code, the text and the frame's bytes; case 7 reads the note at the derived id with its source, scope, compartment and body.
- Faults and state: none.
- Witness: `status` derives the same id. Falsifier: an id that leaves the token out; an onset of the refusal's time.
- Existing check: `the_four_kinds_keep_their_codes_and_texts` (`tod-core/src/records/alert/tests.rs:153`) gains the fifth kind.
- Serves: R9, D2; PR1.

### CL-13 `status-lists-claimable-tasks-at-the-bound`
- Kind: safety. Status: proposed obligation.
- Rule: `Kernel::status` lists, behind the sources' alerts and in the index's order, each task whose count is at or above the bound and whose claimable time is at or before the read's clock, and writes no note. The line is `alert kind=restarts subject=<task id> onset_ms=<the task's creation time> recorded=yes|no`, with `recorded` `no` until a claim was refused.
- Check (always): a task at the bound with its lease expired is listed once with `recorded=no`, after one refused claim with `yes`, and after `cancel_task` no more (case 13); the render case pins the line.
- Faults and state: a task at the bound under a live and under an expired last lease.
- Witness: the index lists a task only while `Pending` or `Running` (`tod-core/src/ports/record_store.rs:631-642`). Falsifier: `status` omits the task, or writes the note.
- Serves: R9, R19, D2; PR1.

### CL-14 `task-shape-changes-in-place`
- Kind: safety. Status: proposed obligation.
- Rule: `Task` gains `grants_since_step: u32` behind `read_private` and ahead of the four common fields; the level stays 1 and each stored body grows by one byte. A store written before the change is discarded, and PR1's decision file is the entry beside which the goldens change.
- Check (always): `task_plain` gains the byte `00` and `task_full` the byte `03`; the field list names the field last of the record's own; a task with the count set reads back whole.
- Faults and state: none.
- Witness: two goldens and a source-text check pin the form today (`tod-core/src/records/form/tests.rs:416-421`; `tod-core/tests/records.rs:113-148`). Falsifier: the field left out of the encoding.
- Existing check: `task_plain`, `task_full`, `nine_records_keep_the_plain_form` and `task_builds_empty_and_full` move.
- Serves: R9, R23, D2; PR1.

### CL-16 `seek-claims-behind-a-full-page-at-the-bound`
- Kind: liveness. Status: proposed obligation.
- Rule: A seeking worker whose page holds only tasks at the bound claims an eligible task behind that page at its next pass, with no cancel. k full pages cost k idle passes ahead of each grant, since a grant drops the seek's cursor.
- Check (always): with a page of 64 and 64 tasks at the bound ahead of one pending task, the first pass reads `Idle` with 64 refused claims and the second reads `Claimed`; the rows at the bound are equal and no cancel is called (case 14).
- Faults and state: both stores answer; the store is not paused.
- Witness: #82's seek as it stands (EK-20). Falsifier: a seek that starts every pass at the front, or that ends on `RestartBound` as it does on `Unavailable`.
- Serves: R9, D2; PR1.

**PR2: the service's wiring and loop**

### SV-02 `args-refused-line`
- Kind: safety. Status: proposed obligation.
- Rule: The entry accepts exactly `serve --mode shadow [--bind ADDRESS] --port PORT --destination private --region REGION [--secret NAME]`, with `--secret` named, empty or absent and never resolved. Every other line ends at status 2 with the one usage line, before any path is touched; the parse reads no environment value and no path, and one function with no wildcard arm judges the pair of mode and destination. For `serve`, `main` reads three environment values, the three references (LS-10), and hands them to the entry with the path of the platform's client, which is one constant: the entry takes that path as an argument, and no setting of the binary changes it.
- Check (always): each refused line of a table, run in a child in a new empty directory, reads status 2, the usage line and an empty directory; the deployment's line parses with `--secret` named, empty and absent, and a marker given as its value occurs in no file and no stream; a search of `tod`'s sources finds, on the path of `serve`, no read of the environment but the three references. From PR2's head to PR7b's the built binary answers the deployment's line with status 2 and the usage line, held by one more line in the two existing usage cases (`usage_errors_print_nothing`, `every_other_line_is_usage`); this line is a guard and holds on its base, and `parse` returns before `main` touches a path.
- Faults and state: another mode; `publish` or `test`; a public bind address; a repeated or unknown word.
- Witness: the deployment's line with an empty `--secret`. Falsifier: a parse that reads the environment; a wiring that admits `(shadow, publish)`; a read of the environment that changes the client's path.
- Serves: R1, R12, R27, D12, D17; PR2, PR4, PR8.

### SV-05 `setup-acts-by-what-it-finds`
- Kind: safety. Status: proposed obligation.
- Rule: The name `data` alone decides: only "not found" builds, under a name of its own, and a standing `data` is opened in place and never rebuilt. A build makes the sink, both stores, the spool, the empty blob and the registration, drops every handle and publishes by one rename, and `var/tod` is synced before the listener binds. A leftover is any entry of `var/tod` other than `data`, `health.json`, the health file's temporary name and, from PR4, the reader's home `client`. A refused `data`, or 8 or more leftovers, ends the start `unhealthy` at status 1; no start opens or removes a leftover, so the eighth cut set-up strands the root until a person removes one, a stated limit of R6.
- Check (always): one case for each finding (no `data`; leftovers; `data`; a `data` with a part moved away; 7 leftovers, which builds; 8 leftovers, which ends `unhealthy`) compares the listing and the inodes of `var/tod`; at the stop point before the rename the process holds no descriptor under the set-up directory; a kill at each stop point of a first start is followed by a start that reads `healthy`.
- Faults and state: `SIGKILL` at each stop point of a set-up; a leftover; a failed rename.
- Witness: a research build outside the repository renamed a closed root and opened it. Falsifier: a rename ahead of the closes, which leaves engine log names in `data`; a refused `data` built again.
- Serves: R2, R6, D10; PR2.

### SV-10 `one-scope-one-cursor-one-commit`
- Kind: safety. Status: proposed obligation.
- Rule: Inside the build the set-up stores the blob of no bytes in the compartment of the scope of `intake`, then commits that scope and the cursor of the source `intake` in one commit, each expected absent; in the service's first form every feed's events stand under that source. The scope reads its own compartment and its publish set is the entry's argument, the empty set; a later start puts no blob and changes neither record.
- Check (always): at the stop point after the put the store holds no scope and no cursor; after a second wiring the two records' bytes and the names under `data/blobs` are equal; the stored scope reads an empty publish set and a read grant on its own compartment. (reachable) an arrival under `intake` is taken in, bound, claimed and woken.
- Faults and state: a kill between the put and the commit; a second start.
- Witness: the stored publish set is the kernel's one input to its denial: a dispatch outside it makes no commit and no port call (`tod-kernel/src/ledger/mod.rs:272-281`), which the kernel's own cases hold. No case of this increment has a run request an effect through the service's loop. Falsifier: a scope with no read grant on its compartment, whose wake is denied (`tod-kernel/src/tasks/wake.rs:23-33`); a second registration.
- Serves: R3, R7, R12, D11; PR2.

### SV-14 `closed-listed-set`
- Kind: safety. Status: proposed obligation.
- Rule: Under shadow the wiring constructs exactly: the record store, the blob store, the spool, the sink file, the health file, the in-memory runner with the fixed peer, the core's in-memory stand-ins for the model, the sandbox and compute (fields of `Ports` that no run of this increment calls), the host's clock and entropy, from PR3 the listener with its gate and the front's trust anchor, and from PR4 the reader of referenced values. None writes to a destination, every path written lies under `<root>/var/tod`, and the reader alone reaches outward, at start alone. The layout is `var/tod/health.json`; `var/tod/data/` with `records/`, `blobs/`, `spool/` and `sink.jsonl`; and from PR4 `var/tod/client/`, the home of the platform's client.
- Check (always): one test in a process of its own destructures the wired value with no rest pattern and compares the descriptor table and a listing of every entry outside `var/tod` across two wirings and one run; the descriptors admitted outside `var/tod` are one read-only descriptor on the system's random device and, from PR3, the listener's socket. The control, a destination opened beside the root, must fail both observers.
- Faults and state: a file planted in the root and in `var`.
- Witness: after a first start `var/tod` lists `health.json` and `data` alone, at modes 0600 and 0700, and from PR4 also the reader's home `client` at mode 0700. Falsifier: a health file written and closed at `<root>/health.json`. A pattern that ends in `..` passes the case itself, so the separate reviewer reads the pattern at each head.
- Serves: R2, R12, D12; PR2, PR3, PR4.
- Open: Writes that neither observer sees (CQ-18).

### SV-16 `the-peer-asks-twice`
- Kind: safety. Status: proposed obligation.
- Rule: The fixed peer, a `ScriptedPeer` of the core's in-memory runner, which is no port trait, asks for the wake context, then commits one step that marks exactly the wake context's pending events handled and finishes, with no wait and no effect. The entry takes no runner or peer and constructs the in-memory runner itself; `tod` holds no dependency on the child-process runner. Limit: the in-memory runner keeps each accepted run for the process's life, so memory grows with ended runs.
- Check (always): for a wake context of zero, one and many pending events the runner's log reads two requests and the end, and the store then holds each of those events `Handled` and none `Pending` under the `Done` task; one arrival run to its end leaves one event `Handled`, one task `Done` with a count of 0 and no operation, wait, note or spend row; a test binds the entry to its exact function type.
- Faults and state: none; the fence refuses a stale holder's late step (EK-7).
- Witness: a finishing step marks its listed events and its task in one fenced commit (`tod-kernel/src/tasks/mod.rs:193-225`). Falsifier: a peer whose step leaves an event `Pending` under a `Done` task; a wiring that takes the child-process runner.
- Serves: R7, R10, R11, D1, D9; PR2.

### SV-19 `the-step-reads-the-pause-first`
- Kind: safety. Status: proposed obligation.
- Rule: One function is the only place under `tod/src` that calls the worker's pass or take-in. It reads the store's scope row first: paused and seeking, it takes arrivals in alone (`Paused`); on a failed read and seeking, it claims nothing (`Unread`); otherwise, and whenever the worker holds a run, it makes one pass. Whether the worker seeks is a phase the step function follows from each pass's answer, since #82's `Worker` shows neither its phase nor its lease.
- Check (always): with the store paused and a seeking worker each step answers `Paused`, arrivals are stored and no task is made; with a claimable task in the store when the pause lands (left `Running` by a killed holder whose lease has passed), each step answers `Paused` and the task's row is equal until `resume`, after which its run ends; with a misshapen row each step answers `Unread`; a pause through the operator endpoint leaves a posted event `Pending` until `resume`; a search finds one call site of the worker's pass and one of its take-in under `tod/src`. (reachable) a run held when the pause lands ends by its own finishing step.
- Faults and state: the operator's pause before a step, over a claimable task, and after a claim; a misshapen store row.
- Witness: a pause, then three arrivals: three events `Pending`, no task. Falsifier: a pass called under a pause, which the step's outcome alone shows once PR1 has landed.
- Serves: R8, D2; PR2, PR5, PR6.

### SV-21 `the-loop-waits-when-there-is-nothing-to-do`
- Kind: liveness. Status: proposed obligation.
- Rule: After an idle pass, a quiet pass, `Unread`, or a paused take-in that stored nothing, the loop blocks until a wake or the idle period of 5,000 ms; after every other outcome it steps again at once. The intake's handler signals the wake after its append returns.
- Check (always): the wait is a parameter of the loop: over an empty spool each step is followed by one wait, a wake inside the wait by a step, and with three arrivals the first wait follows the third run's end.
- Faults and state: none.
- Witness: step, wait, step, wait over an empty root. Falsifier: a loop that spins on idle passes or on `Unread`; a signal ahead of the append.
- Serves: R7, R10; PR2, PR5.

### SV-22 `alerts-on-a-period-of-store-time`
- Kind: liveness. Status: proposed obligation.
- Rule: The loop calls `raise_alerts` for the source `intake` at its first step and again at the first step at which the store's clock reads 30,000 ms or more past its reading at the last call, whatever the step's outcome.
- Check (always): over a store clock the case moves, with one event pending under a pause since the first step at T: the steps at T + 30,000 and T + 60,000 write no note (at T + 60,000 the event is 60,000 ms old, which is not past the threshold), a step at T + 89,999 writes none, and the step at T + 90,000 writes exactly one old-work note.
- Faults and state: a pause; a moved store clock.
- Witness: that sequence. Falsifier: no call; a call at every step; a period judged by the process's own time.
- Serves: R9, D2; PR2.

### SV-23 `the-loop-exits-on-the-record-store's-fault`
- Kind: safety. Status: proposed obligation.
- Rule: After each step and at each wake the loop reads `fault()` of the record store and of the blob store; where either names a fault it writes `unhealthy` with the reason `stores` and the process ends at status 1. Every end of the loop's thread, a panic among them, ends the process with a status above 0.
- Check (always): over a record store handle that a refused commit quarantined, and over a quarantined blob store handle, the loop's child ends at status 1 with the file `unhealthy`, `stores`; over an intake that answers `Unavailable` the loop keeps stepping; a planted panic ends the child with an exit status above 0.
- Faults and state: a quarantined store handle; an unavailable spool; a panic.
- Witness: a store handle keeps its first fault for its life and names it through `fault()` (`tod-store-sqlite/src/store.rs:232-240`; `tod-blob-fs/src/lib.rs:255-260`; EI-21, EI-23). Falsifier: a loop thread that dies while the process stays up.
- Serves: R4, R6, D14; PR2.

### SV-25 `replaced-by-rename-on-a-change-alone`
- Kind: safety. Status: proposed obligation.
- Rule: `health.json` holds one line, one JSON object with exactly `v`, `status`, `reason`, `at_ms`, `started_at_ms`, `pid`, `mode` and `region`; `reason` is null unless `status` is `unhealthy`, then one of `stores`, `spool`, `sink`, `connections`, `listener`, `gate`. Each write goes whole under one fixed temporary name and is renamed over the file, only when `status` or `reason` changes: `starting` first, ahead of any other path and any read of a reference, `healthy` last, never after `unhealthy`. Limit: a write of the file that fails ends the process with status 1 and leaves the last file, whose `pid` names a dead writer.
- Check (always): the key set equals the list; the inode differs across each write and is unchanged across quiet passes and across `pause` and `resume`; over a root whose last process left `healthy` the first write reads `starting` with the child's pid; over a stale temporary file the start still reads `healthy`.
- Faults and state: a kill at `starting`; a kill between the write and the rename; a write that fails, as on a full disk.
- Witness: `starting`, then `healthy`, then no write. Falsifier: two lines; a `paused` member; a write on every pass; a temporary file opened with create-new.
- Serves: R4, R5, R17, D14; PR2.
- Open: A second process over one root (CQ-17).

### SV-27 `a-start-settles-in-one-of-these-states`
- Kind: safety. Status: proposed obligation.
- Rule: Each start settles in one row, and none leaves the process up with `starting`: a refused line (status 2); a `data` that does not open or a failed set-up (`unhealthy` with `stores`, `spool` or `sink`, status 1); from PR8 an error of the connections writer (`unhealthy`, `connections`, status 1); a key or certificate reference that is absent, unresolved, late or refused by the TLS library, or a failed bind (`unhealthy`, `listener`, status 1); a trust-anchor reference that is set and not resolved (`unhealthy`, `gate`, status 1); a key and a certificate in memory and no trust-anchor reference (the unwired gate: `unhealthy`, `gate`, bound on `127.0.0.1`, every request refused, the process stays up); all parts open and all three values in memory (`healthy`, bound as asked). An unwired listener asks no peer for a client certificate, since the TLS library builds no client verifier from an empty bundle. After its start settles the entry prints one line to standard output, which names the bound address and which a case waits on.
- Check (always): one case a row with a stand-in for the reader reads the status, the file's `status` and `reason`, the listener's address and whether the child is still up; in the unwired row the request that a wired gate admits and the eight probes read the refusal; in every row with a value missing, no version of the file that the start writes reads `healthy`.
- Faults and state: a reader that fails, hangs or answers a refused value; a bind that fails.
- Witness: all parts open over an empty root. Falsifier: a read with no deadline; an unwired gate that admits; a start that stays up unwired after a read that failed.
- Serves: R4, R5, R15, R16, R27, D14; PR2, PR3, PR4.

### SV-28 `host-clock-readings-never-go-back`
- Kind: safety. Status: proposed obligation.
- Rule: Readings of the host's clock never decrease, whatever the system's time does. Each draw of the host's entropy is 16 bytes of the system's random device, never padded or seeded, and a draw that cannot be filled panics with one fixed message; so two starts over one root hold different worker ids.
- Check (always): the core's `conformance` for the clock and for entropy pass; over a time source stepped back one millisecond the reading equals the last; over a short read the draw panics.
- Faults and state: a system time that steps back; a short read of the device.
- Witness: `claim` tells claimants apart by worker id alone, and the binary's wiring today gives every process one id (`tod/src/main.rs:28-40`). Falsifier: a raw system time; a seeded stream.
- Serves: R10, R22, D9; PR2.

### SV-30 `each-kill-point-recovers`
- Kind: liveness. Status: proposed obligation.
- Rule: After a kill at any instant and one start over the same root, each acknowledged delivery ends as one event `Handled` and one task `Done`, provided the store is not paused and the task stays under the restart bound. After a kill between a claim and its finishing step the successor is granted once the store's clock passes the dead lease (30,000 ms) plus at most one idle period; the stop signal ends the process by its default action. The loop takes its `Ports` as an argument (SV-23 and JN-2 wrap the store handles it is given).
- Check (always): `SIGKILL` at three points, each a hook of the loop, then a start through the entry and passes to idle: after the append and after the passes that claimed and that finished. The points after intake's commit and after the bind lie inside one pass of #82's worker, between which the loop holds no state; they stay with the existing cases (EI-8 and EI-9 over the same adapters, EI-15 in memory) and have no case here. The claim's case reads an idle pass and the first holder while the store's clock stands inside the lease, then moves the clock 30,001 ms, never sleeps, and reads a count of 2 and a new holder. The same points are entered through the endpoint after a 202.
- Faults and state: a kill at each of three points; the stop signal; then a fault-free start. A kill while an effect stands `Dispatched` is DR-7's.
- Witness: a research build outside the repository recovered at each point. Falsifier: a successor that reuses its predecessor's worker id.
- Serves: R6, R10, D1, D2; PR2, PR5.

**PR3 and PR4: the listener and its gate**

The listener's crate names `rustls` with `ring`, `std` and `tls12`, and `httparse`. The reader's crate and `tod` name `serde_json` and `serde` with `derive`, and the reader names `zeroize`. Each adapter crate stands behind a default feature of `tod`. Tests make every key and certificate in memory at run time with the dev-dependency `rcgen` and hand them to a stand-in through a pipe: no file, in the repository or in a scratch directory, holds a private key in any encoding.

### LS-1 `bind-loopback-or-private`
- Kind: safety. Status: proposed obligation.
- Rule: The process binds one listening socket at one bind site, to `127.0.0.1` where `--bind` is absent or the gate is unwired and otherwise to the given address; the bind site itself refuses an address outside `127/8`, `10/8`, `172.16/12` and `192.168/16`.
- Check (always): for each row of bind argument and wired state the listener's local address is the expected one; a search finds one bind call in non-test code and no wildcard address.
- Faults and state: an unwired gate with `--bind 127.0.0.2`; the constructor given `0.0.0.0`, `[::]` or a public address.
- Witness: wired with `--bind 127.0.0.2` binds it. Falsifier: unwired with the same argument binds it too.
- Serves: R13, R16, R27; PR3.

### LS-3 `head-bounds-and-framing`
- Kind: safety. Status: proposed obligation.
- Rule: A head is at most 16 KiB and 64 headers, and a body's length comes from exactly one `Content-Length` of digits. `Transfer-Encoding`, a repeated `Content-Length`, a length that is no number, a target that is no origin-form path and a declared length over the action's bound (1,048,576 bytes for the intake, 4,096 for the operator, 0 for the reads) read the one refusal, and no body byte is read before admission.
- Check (always): each bound at its value and one past it; each framing fault reads the refusal with no handler run; over a scripted stream no read follows the head's end for any refusal.
- Faults and state: a hostile head; a declared body with no body byte sent.
- Witness: a head of exactly 16 KiB with 64 headers is parsed. Falsifier: `Transfer-Encoding: chunked` reaches a handler; the body read before the gate answers.
- Serves: R13, R15, D5, D7; PR3, PR4.
- Open: The bounds against what the front forwards (CQ-3, CQ-4).

### LS-6 `bounded-pool-and-deadlines`
- Kind: safety. Status: proposed obligation.
- Rule: Eight worker threads each accept on the one listening socket, so at most 8 connections are in service, and the listener holds no accept thread and no queue of its own. A peer past the eight waits in the system's backlog, whose length is the standard library's and the host's and no figure of this specification. A panic in a handler closes that connection and leaves 8 workers. One total deadline covers the handshake and the head (10 s), one the body (30 s) and one the write of the answer, each counted from the worker's accept, and no read or write extends it. Limit: peers that send nothing hold the workers for one head deadline each, and while they do a verified peer's connection waits.
- Check (always): with the handler held on a latch 8 requests are in service, and a ninth is answered once one ends; after a handler panics 8 are again in service; over a scripted stream that yields one byte a read from the handshake's first byte on, under an injected clock, the connection fails at the one deadline of handshake and head, and a second script fails at the body's.
- Faults and state: silent peers; a peer that sends one byte per interval; a handler that panics.
- Witness: a ninth request is served once one ends. Falsifier: a worker that a handler's panic ends; a timeout per read.
- Serves: R13, D7; PR3.

### LS-7 `closed-outcome-set`
- Kind: safety. Status: proposed obligation.
- Rule: Every accepted connection yields at most one parsed request and ends in exactly one of three outcomes: closed with no HTTP byte (a failed handshake, a passed deadline, a head over a bound or one that does not parse, a panic), the one refusal, or a handler's answer. A head that parses whole inside both bounds on a completed handshake reads the refusal or an answer.
- Check (always): each cause asserts one outcome; two whole requests in one write read one answer, then end of stream; the deployment's eight probes read 403 with 0 bytes.
- Faults and state: each cause above.
- Witness: an anonymous GET reads the refusal. Falsifier: a parsed head with a framing fault closes the connection, so a probe reads no answer; a second request answered.
- Serves: R13, R15, D5; PR3.

### LS-9 `client-certificate-requested-not-required`
- Kind: safety. Status: proposed obligation.
- Rule: A wired listener asks each peer for a client certificate and requires none: a peer with none completes the handshake, over TLS 1.2 or TLS 1.3, and every request on its connection reads the one refusal. An unwired listener asks for none (SV-27). Session resumption is off, so "verified" always means this handshake verified a chain. A fact beside the rule: a resumed session's chain would be one that this process verified against this start's anchor; the rule keeps admission on what the cases of this catalog read.
- Check (always): a client with no certificate completes a handshake and reads the refusal on each of the four paths; a verified client that holds a session from a first connection makes a second, and the second reports a full handshake.
- Faults and state: a client that offers the session of an earlier connection.
- Witness: the deployment's probe. Falsifier: a required certificate, so the probe reads no answer; no request for one, so the front sends none; a resumed session that carries an earlier chain.
- Serves: R13, R15, D3, D7; PR3, PR4.

### LS-10 `key-by-reference`
- Kind: safety. Status: proposed obligation.
- Rule: At each start the reader of referenced values, an adapter crate of its own, resolves three references once each. `main` reads them from the environment, and each is the name of a value of the platform's secret store: `TOD_TLS_KEY` (a sealed value: the listener's private key as PEM text), `TOD_TLS_CERT` (its certificate with its chain) and `TOD_FRONT_CERT` (the front's client certificate, which is the trust anchor). For each the reader starts the platform's command-line client as a child at a path that the entry takes as an argument and that `main` always passes as one constant (SV-02), with a cleared environment of fixed values, its home at `var/tod/client` and the reference as an argument, and reads at most 16 KiB of its output through a pipe into a buffer zeroed on release. A reference outside the grammar of a value's name starts no child; a read ends inside its deadline, a parameter that the service sets to 5 seconds, or its child is killed; a sealed value held in clear is refused; and the fault is a bare word.
- Check (always): over a stand-in program in the client's place a good answer is returned equal; a status above 0, output past the bound, a plain value asked as sealed and, with the deadline as a parameter set to 1 ms and the wait injected, over a stand-in that never answers, a passed deadline each give a bare-word fault with the child gone; a reference that begins with `-` starts no child; the stand-in's own report shows an environment of the fixed names alone, with a marker variable of the parent absent, and a home at `var/tod/client`; the key's bytes are in no output and no file under the root. The buffer's zeroing is held by its type, which the case names.
- Faults and state: a client that fails, hangs (played under an injected wait) or answers too much; a key that does not match its chain.
- Witness: a research build outside the repository read referenced values this way. Falsifier: the key written to a file; a fault that holds bytes of an answer.
- Serves: R5, R12, R17, R22, R27; PR4.
- Open: The client's read with the host's instance role (CQ-5).

### GT-2 `one-refusal`
- Kind: safety. Status: proposed obligation.
- Rule: Every refusal is the same bytes for every cause: `HTTP/1.1 403 Forbidden`, `Content-Length: 0`, `Connection: close` and the empty line, with no `Date` and no body, built by one function. The cause moves one of two counters, refusals on a direct and on a verified connection; a connection that sends no request counts as none.
- Check (always): every variant of the cause, walked through a total function, gives equal wire bytes on a direct and on a verified connection; after one refusal on a direct connection and two on a verified one the counters read 1 and 2, and a connection closed before it sent a request moves neither.
- Faults and state: every refusal cause.
- Witness: a forged probe and an unknown path read equal bytes. Falsifier: a body, a `Date`, or a header that one class alone writes.
- Serves: R15, R19, D5; PR3.

### GT-3 `action-by-exact-pair`
- Kind: safety. Status: proposed obligation.
- Rule: The action is selected by byte equality with one of four pairs, `POST /v1/intake`, `GET /v1/health`, `GET /v1/reports`, `POST /v1/operator`; the gate decodes, folds and cleans nothing. Authorization per action is the managed front's, and the host holds no table of roles.
- Check (always): each near miss is refused: a trailing slash, a query, a doubled slash, a percent-encoded letter, an upper-case path, a lower-case method, `HEAD`, `OPTIONS`, the other method of a path, an absolute-form target.
- Faults and state: a hostile request line.
- Witness: the four pairs select four actions. Falsifier: `GET /v1/health?x=1` admitted; `HEAD` served as `GET`.
- Serves: R14, R15, D5, D6; PR3, PR4.
- Open: Whether each method of the front reaches its own path alone (CQ-3).

### GT-5 `no-bypass`
- Kind: safety. Status: proposed obligation.
- Rule: A handler runs only with the one admission function's value, which has no constructor outside the gate's module. No variable, feature, argument or setting makes the gate admit without a verified connection, and the workspace implements no certificate-verifier trait of the TLS library and names no item of its `danger` modules. No setting of the binary changes the program that answers the three references, the trust anchor among them: the entry takes the client's path as an argument and `main` passes one constant (SV-02).
- Check (unreachable): an admission without verification: a `compile_fail` doc test builds the value outside the crate and differs from a doc test that compiles in that one expression alone; a search finds none of those names and, in the listener's crate outside its tests, no read of the environment and no branch on a feature or on `cfg(test)`; with bypass-shaped variables set every refusal case reads the same with a handler count of zero.
- Faults and state: bypass-shaped variables in the environment.
- Witness: a test admits through the constructor with a certificate it made in memory. Falsifier: a router branch ahead of the gate; a branch on a test variable.
- Serves: R14, R16, R27, D3; PR3, PR4.

### GT-6 `verified-connection-only`
- Kind: safety. Status: proposed obligation.
- Rule: A request is admitted only on a connection whose handshake the TLS library completed with a client certificate that its own verifier checked against the configured trust anchor bundle (one or more certificates, PEM) and whose bytes equal a certificate of that bundle; the test runs before any header is read. Tod's code checks no signature, chain or date itself. A presented certificate that the library does not verify ends the handshake with a TLS alert, and no HTTP byte is written; one that the library verifies and that equals no certificate of the bundle reads the one refusal and counts as a direct connection.
- Check (always): a certificate whose bytes equal one of the bundle's is admitted over TLS 1.2 and TLS 1.3, and a bundle of two certificates admits either; a certificate that the library verifies under the bundle but whose bytes equal none of the bundle's (a second leaf of an authority in the bundle) reads the refusal; no certificate reads the refusal; a certificate of another authority leaves a gate count of zero and no HTTP byte, and the client reads a TLS alert: inside its handshake over TLS 1.2, and at its first read after its own handshake returned over TLS 1.3.
- Faults and state: certificates the test made in memory, a second leaf of an authority in the bundle among them. An expired certificate and one for server authentication alone are the library's to refuse and have no case here.
- Witness: a self-signed certificate with no extension, admitted as its own trust anchor. Falsifier: a gate that admits every certificate the library verified; a verdict taken from a verifier of the workspace's own, or from a header.
- Serves: R14, R15, R27, D3; PR4.
- Open: Whether the front presents its generated certificate on its private integration (CQ-1); a second front with the same certificate (CQ-16).

### GT-8 `principal-on-verified-only`
- Kind: safety. Status: proposed obligation.
- Rule: On a verified connection the request holds exactly one header named `x-tod-principal`, in any ASCII case, with one value of 1 to 2,048 bytes of visible ASCII (0x21 to 0x7E) and no comma; none, two or a value outside those limits reads the refusal. The host judges no form of the value, which nothing reads in this increment; a comma also joins two values, so a session name that holds one is refused; 2,048 is the greatest length of a role's ARN in the platform's identity API (https://docs.aws.amazon.com/IAM/latest/APIReference/API_Role.html). The header is read on no other connection and reaches no log line, error, health field, record, spool entry or sink line.
- Check (always): over the matrix of (verified, direct) by (absent, empty, one value, two values, two in two letter cases, one value that holds a comma) one cell admits; a value of 2,048 bytes admits and one of 2,049 reads the refusal; a marker in the value is found in no captured line and no text file under the root.
- Faults and state: a direct caller that sends the header; a caller through the front that sends its own.
- Witness: verified, one value. Falsifier: a direct connection with a value admitted; of two values the first taken.
- Serves: R14, R17, D3; PR4.
- Open: The header's value and its replacement at the front (CQ-2); a second front (CQ-16).

**PR5: the four endpoints**

### EP-1 `intake-reads-three-members`
- Kind: safety. Status: proposed obligation.
- Rule: The intake handler admits a body exactly when the whole body is one well-formed JSON object in UTF-8 of at most 1,048,576 bytes whose `v` is the integer 1, whose `feed` is 1 to 59 bytes of the label alphabet and whose `id` is 1 to 256 bytes, none of the three repeated. An admitted body becomes one append under the source `intake`: key the decoded `id`, kind `feed.<feed>`, payload the body byte for byte, no subject, task or correlation id.
- Check (always): a table of bodies reads 202 for the rows that meet the rule and 400 with 0 bytes for the others (each bound at its value and one past it; `v` as 2, `1.0`, `"1"`; a repeated `id`; a malformed tail; invalid UTF-8 in an unread member); a second spool handle reads the delivery's key, kind and bytes equal. (unreachable) the take-in's refusal of an oversized arrival: after the loop took in every 202 row of the table, the rows at each bound among them, each has its event and the cursor of `intake` holds no failure.
- Faults and state: hostile bodies; a body that names a task, a correlation id and subjects.
- Witness: `{"v":1,"feed":"dst","id":"a"}` reads 202. Falsifier: an empty `feed` admitted; a handler that stores its own re-serialized document.
- Serves: R18, D11; PR5.

### EP-3 `intake-durable-before-202`
- Kind: safety. Status: proposed obligation.
- Rule: No byte of a 202 is written before the spool's `append` returned a position; 202 with `{"v":1}` says the delivery is durable and will be handed to the kernel, and does not say the event is new, bound or run. 400 with 0 bytes means this body will never be taken and nothing was appended; 503 with 0 bytes is one class, by a total map from the spool's error kinds (`Refused`, `Unavailable`, `OutcomeUnknown`), and the handler never appends a second time itself. The host's answers are 202, 200, 400, 503 and the one refusal. Every answer carries `Content-Length` and `Connection: close`; one with a body carries `Content-Type: application/json` and one of 0 bytes carries none; the host reads no `Content-Type`, `Accept` or `Host` of a request.
- Check (always): at a stop point between the append's return and the answer a second handle reads the delivery; the case's client records each `id` answered 202, kills the child, starts it again and finds each as a pending delivery or a stored event; a unit case walks the total map over the spool's three error kinds and reads 503 with 0 bytes for each; for each 400 row the source's last position is unchanged. The 503 over the real spool is held by the unit case of the map alone, since the adapter's wait for its lock is a fixed 5,000 ms and no case waits or sleeps. Each answer read here carries exactly its header set, the 202 parses as one JSON document whose `Content-Length` equals its bytes, and its member names equal one golden list.
- Faults and state: `SIGKILL` between the append and the answer; each of the spool's three error kinds, given to the map.
- Witness: a 202 whose delivery a second handle reads before the answer is written. Falsifier: a handler that answers and then appends; an append made before `feed` is judged; a 503 that carries a body or a type; a removed or renamed member.
- Serves: R10, R18; PR5.

### EP-5 `intake-repeat-is-one-event`
- Kind: safety. Status: proposed obligation.
- Rule: Every admitted post reads 202, also for an `id` accepted before and also where its bytes or its `feed` differ; over any number of posts of one `id` the store holds one event and one task, and the first stored body and kind stand. The key is one namespace across every feed, and no fingerprint is kept.
- Check (always): body A and then body B under one `id` and another `feed`, run to idle: 202 twice, the last position up by 2, one event with A's payload hash and kind, one task `Done`; a third post after `Handled` leaves no second run.
- Faults and state: a lost answer, after which the client posts again; a repeat before the take-in and after `Handled`.
- Witness: that case. Falsifier: a handler that looks the key up and answers another status; a dedupe by payload.
- Serves: R10, R18, D11; PR5.

### EP-7 `operator-closed-route`
- Kind: safety. Status: proposed obligation.
- Rule: The operator handler admits exactly an object with `v` (the integer 1), `command` and, for `cancel` alone, `task`; any other member, another `v`, or a form the parser answers usage for reads 400 with 0 bytes and makes no store call. The handler holds a value of a type with exactly the four operator commands, so a word that a later pull request adds to the binary's parser is no route.
- Check (always): the four forms read 200; each other word of the binary's grammar at the head under test, an unknown word, `cancel` with no task, `task` beside `status`, an unknown member and `v` 2 each read 400 with every record's version unchanged.
- Faults and state: hostile bodies; PR8's head, whose parser holds `load`, `drill`, a hidden word and `serve`.
- Witness: `{"v":1,"command":"pause"}`. Falsifier: at PR8's head `{"v":1,"command":"serve"}` reaches a new arm.
- Serves: R19; PR5, PR8.

### EP-8 `operator-answer-is-the-command`
- Kind: safety. Status: proposed obligation.
- Rule: A command that ran answers 200 with `{"v":1,"exit":N,"out":[...],"err":[...]}`, written after the runner returned: `exit` is 0 or 1, and the lines equal the binary's command on `var/tod/data` of the root over one reading of the store's clock. 200 means the command was run; `exit` says whether it succeeded.
- Check (always): for each command, and for `cancel` of an absent id, the runner over the case's own handles and the endpoint give equal `exit`, `out` and `err`; `pause`, `resume` and `cancel` sent twice give the same `exit` and equal rows. The 200 carries the header set of EP-3, and its member names equal one golden list.
- Faults and state: a caller that closes its connection before the answer.
- Witness: `cancel` of an absent id reads 200 with `exit` 1 and one `err` line. Falsifier: a handler that drops `err` or answers before the runner returns.
- Serves: R19; PR5.

### EP-11 `health-is-the-last-pass`
- Kind: safety. Status: proposed obligation.
- Rule: `GET /v1/health` answers 200 whatever `status` reads, with bytes built whole before the listener takes a connection, from one pass of the loop: the file's members and `paused`, `leases_held`, `sources` (for `intake`: `source`, `state`, `accepted`, `pending`, `oldest_pending_age_ms` or null) and `gate` (`refused_direct`, `refused_verified`, from 0 with each process). `leases_held` reads 0 or 1, derived from the phase the step function follows (SV-19). The handler reads no store and never calls `status`.
- Check (always): after n accepted posts, k of them repeats, and passes to idle: `accepted` n, `pending` 0, state `quiet`; with the loop held behind a take-in, `pending` reads n less k and `oldest_pending_age_ms` the age by the store's clock; after a `pause` and one pass `paused` reads true; two reads with no pass between are byte-equal; with the loop held, a pause through the operator's handles changes neither the answer nor any record; after a restart `accepted` holds and the gate's counts read 0. The 200 carries the header set of EP-3, and its member names equal one golden list.
- Faults and state: the loop held at a stop point; a kill and a restart.
- Witness: three posts, one a repeat. Falsifier: figures built for each request; a handler that calls `Kernel::status`.
- Serves: R19, D14; PR5.

### EP-13 `reports-complete-lines`
- Kind: safety. Status: proposed obligation.
- Rule: `GET /v1/reports` answers 200 with `{"v":1,"reports":[...]}`, always the whole list: every complete line of the sink in file order, verbatim, a partial last line left out. A later answer has every earlier one as its prefix, and an unreadable sink reads 503 with 0 bytes; the list is empty in this increment. In the service's first form a line holds the keys `key`, `destination`, `payload`, `payload_hash` and `receipt`, and a reader ignores a key it does not know.
- Check (always): a fresh root, and a root after N posted events ran to their end, read `[]`; after the case wrote one line through the file destination's own handle, the answer holds one entry equal to the file's line; with a torn tail the answer holds the complete lines alone. The 200 carries the header set of EP-3 and one golden list of member names, and the 503 carries `Content-Length: 0` and no `Content-Type`.
- Faults and state: a partial last line; an unreadable sink.
- Witness: one line, one entry. Falsifier: a handler that parses a line and prints it again; one that answers the torn tail.
- Serves: R19, D13; PR5.

### EP-14 `no-clear-payload-path-or-engine-text`
- Kind: safety. Status: proposed obligation.
- Rule: No answer, no line of the process's standard output or standard error, no error value and no text file under the root holds a byte run of a request's payload, of a refused body, of a header value or of the listener's key, a path, or an engine's text. The listener writes no log line that a request can drive.
- Check (always): a marker that an accepted payload, refused bodies, each header value and the principal's header held is found in no text file under the root, no answer, no captured line and neither text form of any error; the key is found in none of these and in no file under the root, searched as raw bytes, as hexadecimal digits and as the base64 text of its PEM body; the control, the marker written in clear to a file under the root, is found.
- Faults and state: a failed handshake; a head that does not parse; an unavailable spool.
- Witness: the sink holds payloads as hexadecimal digits. Falsifier: a handler that logs the JSON reader's error; a parse error that prints the head.
- Serves: R17, R27; PR3, PR4, PR5.

**PR6: the loads**

### LD-3 `one-line-and-status`
- Kind: safety. Status: proposed obligation.
- Rule: Standard output holds exactly one line, `{"v":1,"load":NAME,"figures":{...}}`, with `"error":WORD` where the figures are empty; the names are `burst_intake` and `oldest_pending_age` for `burst`, `oldest_pending_age` and `runs` for `concurrent`, `hot_bytes`, `bytes_per_event` and `events` for `growth`, `recovery_throughput` and `items` for `recovery`. A figure is a whole count or a finite value above zero, printed only where the bench's own acceptance takes this run's reading; `growth`'s repository check, a prefix of the mix through the library function, prints empty figures under that acceptance; the status is 0 where the line was written and 2 with the command's own usage line for other words.
- Check (always): the built binary started with `load NAME --json` for `burst`, `concurrent` and `recovery` reads status 0 and one line with the load's names as numbers; `growth` over a prefix of its mix, through the library function, prints empty figures; a reading with one count short or a value that is not finite, and a failed workload, read status 0 with empty figures and an error word that holds no path; the burst workload under clocks that put the age at 150 prints 150.
- Faults and state: a failed workload; a reading that is not finite.
- Witness: a reading the bench accepts (EE-20). Falsifier: a constant; a failed workload that exits 1; a number that is not finite.
- Serves: R21, R24, D16; PR6.

### LD-4 `private-directory`
- Kind: safety. Status: proposed obligation.
- Rule: A load makes one directory of its own under the absolute directory `TMPDIR` names, or under `/var/tmp`, by a create that fails where the name exists, mode 0700, and writes under it alone; it removes it by name with no walk on success and leaves it after a failure.
- Check (always): the parent's listing after a measured run equals the listing before; after a failed run it holds one more entry of mode 0700; the working directory's listing is unchanged.
- Faults and state: a failed load; a world-writable parent.
- Witness: it is no `Scratch` of the existing kind, whose removal refuses a world-writable parent (`tod/src/stores.rs:250-350`). Falsifier: mode 0755; removal by a walk.
- Serves: R21, D16; PR6.

### LD-5 `concurrent-ends-300-runs`
- Kind: liveness. Status: proposed obligation.
- Rule: `concurrent` appends 300 arrivals (the key and the payload alone of each mix event) on a root the service's set-up made, steps the service's step function until every run ended, and prints `runs` only where the store holds 300 events `Handled` and 300 tasks `Done`; a bounded count of steps with no progress ends it with an error word. Its age is read from the store's clock, which `main` opens on the host's clock.
- Check (always): the library function leaves 300 events `Handled`, 300 tasks `Done` and a drained spool; with the store paused it prints empty figures and leaves no task; on a store clock the case advances by a schedule the age equals the computed value, and a second schedule gives a second value; one unit case holds that the function `main` calls opens the store on the host's clock.
- Faults and state: a paused store; a store clock moved by a schedule.
- Witness: the measured run. Falsifier: `runs` that counts appends; a counter clock in `main`, which prints a constant age.
- Serves: R8, R21, D16; PR6.

**PR7a and PR7b: the drills**

### DR-1 `own-directory-live-root-unopened`
- Kind: safety. Status: proposed obligation.
- Rule: A drill and its holder child open files under one directory alone, which the drill made with mode 0700 under `TMPDIR` or `/var/tmp`; its world is the service's set-up and registration over real adapters on a clock the drill moves, with `test` the one destination admitted. The drill writes a marker file named `drill` into its directory before it starts the holder, and the holder's hidden word opens a directory only where that file stands in it.
- Check (always): the built binary, run with a wired root as its working directory and `TMPDIR` elsewhere, leaves that root's listing, sizes and inodes unchanged; the hidden word given the wired root's data directory, which holds no marker, reads status 2.
- Faults and state: the hidden word given a directory it does not own.
- Witness: a passing run leaves its parent empty. Falsifier: a hidden word that accepts any directory that holds `records/`.
- Serves: R20, D15; PR7a, PR7b.

### DR-2 `verdict-is-total`
- Kind: safety. Status: proposed obligation.
- Rule: The verdict is a total function of five facts, in this order: a violation is `fail`; else a world that was not built, or a fault its outside observer did not see, is `invalid`; else a zero premise count of one of the drill's two named predicates (`i5_e` and `end_intake`; `i3_c` and `end_waits`; `i2_a` and `end_operations`), or a missed expected answer, is `fail`; else `pass`. Each drill function takes one switch that leaves its recovery out, which no word of the command line sets. After each step a snapshot goes to the core's `check_state` and `check_step`, and each health reading of `stop-intake` goes to `i5_e`, which the state check does not call.
- Check (always): the verdict function over all 32 combinations of the five facts gives `pass` for exactly one; under the switch four seeds a drill each read `fail` with their clauses (I1.e; `end_waits`, with one wait left open at every seed; I2.m and I2.i).
- Faults and state: the recovery left out.
- Witness: each predicate is a pure function that counts its premises (`tod-core/src/predicates/mod.rs:54-151`). Falsifier: `pass` with a zero premise count; a switch that is ignored.
- Serves: R20, R26, D15; PR7a, PR7b.

### DR-4 `one-line-and-status`
- Kind: safety. Status: proposed obligation.
- Rule: Standard output holds exactly one line, `{"v":1,"drill":NAME,"result":"pass"|"fail"|"invalid","seed":N,"invariants":[...],"faults":[...],"violations":[...]}`; the status is 0 where it was written, whatever the result, and 2 with the command's own usage line for other words. The schedule is drawn from the one seed before the first step; `main` reads no `TOD_SEED`, and a repository test passes the seed to the library function.
- Check (always): the built binary started with `drill NAME --destination test --json` reads status 0, `pass` and a whole-number `seed`, and its directory is gone; the library function given that printed seed prints the same line byte for byte, and given N prints `"seed":N`; two runs at one seed print equal bytes. (sometimes) the seeds 0 to 11 show two schedules for each drill.
- Faults and state: a step's error, which becomes a verdict and never a panic.
- Witness: seed 7, twice. Falsifier: a failed drill that exits 1; a printed seed that differs from the one drawn from.
- Serves: R20, D15; PR7a, PR7b.

### DR-5 `stop-intake-reads-i5`
- Kind: safety. Status: proposed obligation.
- Rule: The fault is no intake call while the store's clock passes the source's staleness bound, and its observer is the kernel: the source reads `Quiet` at the bound and `Stale` one millisecond past it, `raise_alerts` records one note, and `status` lists one standing stale alert. Each health reading goes to `i5_e`. After the recovery the burst appended during the stop is stored and a second raise records nothing.
- Check (always): at the seeds 0 to 11 the result is `pass`; `i5_e`'s premise count equals the count of readings, `end_intake`'s equals the burst's size, and the store holds one stale note.
- Faults and state: a stopped intake and a moved store clock; no pending event older than 60,000 ms.
- Witness: `intake_health` commits nothing and reads `Stale`, `Unreadable`, `Busy` or `Quiet` from the cursor and the store's clock (`tod-kernel/src/intake/mod.rs:258-296`). Falsifier: staleness judged at the bound itself; the alert recorded twice.
- Serves: R19, R20, D15; PR7a.

### DR-6 `cancel-wait-first-settlement-stands`
- Kind: safety. Status: proposed obligation.
- Rule: One task registers one wait; the cancel is the first of the three settlement calls made after the registration, and the order of the completion and the timeout behind it is drawn. Where the seed draws an early completion, the registration stores the wait `Completed` and every later call finds it settled; the observer is the kernel's answers.
- Check (always): at the seeds 0 to 11 the result is `pass`, the premise counts of `i3_c` and `end_waits` are above zero, and the stored wait's state equals the first settlement's. (sometimes) the seeds hold an early and a late run.
- Faults and state: the drawn order of cancel, completion and timeout; a completion taken in before the registration.
- Witness: a wait settles once and keeps its row (`tod-kernel/src/tasks/mod.rs:494-571`; `first_settlement_wins`, sealed `invariants.rs:3022`, read). Falsifier: a later settlement that overwrites the state.
- Serves: R20, D15; PR7a.

### DR-7 `kill-after-accept-one-write`
- Kind: safety. Status: proposed obligation.
- Rule: The fault is `SIGKILL` of the holder child after the destination's hook reported an accepted write and before the outcome's commit, then one accepted write whose answer is lost. The successor, with another worker id, reads `LeaseHeld`, then past the lease confirms the write by lookup; after the lost answer the first `dispatch` returns `Unknown`, the second the error `OutcomeUnknown` with no send, and `reconcile` returns `Confirmed`.
- Check (always): at the seeds 0 to 11 the result is `pass`; the holder's exit is by signal 9; the operation reads `Dispatched` with no receipt and the file holds its line; the successor's log holds lookups and no `deliver`; for the lost answer the hook's record holds one `deliver` and one `lookup`, and the sink one line.
- Faults and state: `SIGKILL` at the hook; a moved store clock; one unknown outcome armed.
- Witness: seed 0. Falsifier: a successor that sends again, which the call log alone shows; one worker id for both; a successor wired to a sink of its own.
- Serves: R10, R20, D15; PR7b.

### DR-9 `hook-is-a-conforming-destination`
- Kind: safety. Status: proposed obligation.
- Rule: The file destination's hooked form passes the port's two conformance suites, records each `deliver`, each `lookup` and each append's sync in call order, and runs the caller's closure once after each accepted write, after the line's last byte is accepted and synced, and never for a repeat of a key. Armed, it answers the kind `OutcomeUnknown` for one accepted write, which stands; the service's wiring constructs the plain form alone.
- Check (always): both suites pass over the hooked form; the closure's call count is 1 for a new key and 0 for a repeat; the hook's record shows the append's sync returned before the closure ran, and inside the closure a `lookup` through a second handle returns the operation's receipt; the armed write's next `lookup` returns its receipt.
- Faults and state: a kill inside the closure, which tears no line.
- Witness: the plain form passes both suites today (`tod-destination-file/tests/conformance.rs:183`, read). Falsifier: a closure that runs ahead of the append's sync, or under the file's exclusive lock.
- Serves: R10, R20, D13, D15; PR7b.

**PR8: the join**

### JN-2 `connections-written-at-every-start`
- Kind: safety. Status: proposed obligation.
- Rule: Every start calls #192's connections writer for the two admitted connections under the scope of `intake`, outside the build of `data`; the call returns before the first `healthy` and before the listener's first accept, and an error from it ends the start `unhealthy` with the reason `connections` at status 1. A cut call is completed by the next start, and a repeat commits nothing.
- Check (always): at the entry's seam, one case starts over a root that the set-up built and that holds no connection record, which is the root a kill ahead of the writer's call leaves, and reads two connection records `Admitted` under the scope's compartment; a second start leaves both versions unchanged. Over wrapped store handles a writer whose commit is refused ends the start `unhealthy` with `connections` at status 1, which is the one observer of that reason. The cut states inside the call are #192's own cases, and no case kills a child around the call.
- Faults and state: a root that holds no connection record; a writer whose commit is refused.
- Witness: a first start commits 2, a second 0. Falsifier: a call inside the build of `data`, which runs at a first start alone.
- Serves: R3, R4, D17; PR8.

### JN-3 `end-event-binds-from-the-word`
- Kind: safety. Status: proposed obligation.
- Rule: The commit that makes the binary accept `serve` adds the decision file that ends in-place changes of stored shapes; from that commit a stored shape changes only by a level raise that is read before it is written.
- Check (by the separate reviewer, from the pull request's list of commits): the arm and the end event's decision file stand in one commit, and no later commit edits a golden. No test at one head observes this order, so no case reads `docs/decisions/` for the file; the goldens pin each kind's stored bytes (`tod-core/src/records/form/tests.rs:486-487`).
- Faults and state: none.
- Witness: PR8's first commit. Falsifier: the arm in one commit, a golden's edit in the next, the file in a third.
- Serves: R23, D17; PR8.
- Open: No observer holds a stored shape across heads (CQ-19).

### JN-4 `contract-test-plays-the-deployment's-reads`
- Kind: safety. Status: proposed obligation.
- Rule: The deployment's reads are played in Rust at two seams. At the entry's seam the cases of PR3, PR4 and PR8 pass in a stand-in that answers a key and a certificate chain made in memory and, from PR4, a trust anchor (from PR4 it is a program given as the client's path), and hold the health read (the file's text pasted into one line that must parse as JSON), the listener's local address, the eight probes (to each path a bare `GET` and one with a malformed SigV4 `Authorization` header, from a client with no certificate, each reading 403 with 0 bytes), one request with a client certificate the test's anchor verifies, which is answered, and the connections writer's records (JN-2). Over the built binary PR8's case holds that the deployment's line is accepted and that a start with no reference ends `unhealthy` with the reason `listener` at status 1. From PR2's head to PR7b's the guard of SV-02 holds that the deployment's line reads status 2 and the usage line. Limit: no repository test reads `main`'s own lines on the healthy path, the three names of the environment and the call of the entry; their first reading is a host-run line of PR8's deployment of its own head, ahead of its merge.
- Check (always): those reads, each reader with its control: a health file of two lines fails the paste, and a stand-in answer that carries a body fails the probe's reader.
- Faults and state: a start of the built binary with no reference; the case makes no call to the platform.
- Witness: the default branch today refuses the word (`tod/src/cli.rs:54-74`). Falsifier: a listener that requires the client certificate; an earlier pull request that adds the word.
- Serves: R1, R4, R13, R15, R16, R26, R27, D17; PR2 to PR8.

## PR1's cases and the sentences they hold

Cases 1 to 13 ran in a research build outside the repository; case 14 is new.

| # | Case | The sentence it holds |
|---|---|---|
| 1 | `paused_store_refuses_every_claim` | While the store's own scope row holds a pause time, `claim` answers `Paused` for every task id, ahead of every other answer, after one read of that row, with no clock read and no commit. |
| 2 | `a_granted_claim_reads_the_stores_row_once_and_checks_it` | A granted claim reads the store's scope row once, ahead of the task, and its one commit checks that row at the version read, or as absent, beside the task's put. |
| 3 | `pause_racing_a_claim_wins` | A pause that commits between a claim's read of the store's row and its commit fails that commit, and the call answers `Paused` with the task row unchanged. |
| 4 | `a_pause_on_the_tasks_own_scope_refuses_no_claim` | `claim` reads the store's own scope row alone: a pause on a scope of the task's chain refuses no claim. |
| 5 | `claim_propagates_a_failed_or_misshapen_store_row` | A failed read of the store's scope row, and a row out of the store's own shape, each answer `Unavailable` with nothing written. |
| 6 | `a_lease_taken_before_the_pause_renews_and_steps` | `renew` and `commit_step` read no pause, so a lease granted before a pause renews and commits its steps under it. |
| 7 | `claim_past_the_bound_is_refused_and_alerts_once` | A task takes at most 8 grants with no committed step between them; the claim that would be the ninth answers `RestartBound`, the first such claim writes one note that names the task, and a later one writes nothing. |
| 8 | `a_committed_step_sets_the_count_back` | `Task` holds a count of grants since its last committed step: a granted claim raises it by one and a committed step sets it to zero. |
| 9 | `park_and_wake_cycles_pass_the_bound_in_tokens_and_are_never_refused` | The fencing token does not serve as the count, since it rises on every grant of a task's life: a task that parks and wakes more than 8 times is never refused. |
| 10 | `renewals_and_effect_requests_keep_the_count` | Every other write of a task row, a renewal, an effect request and a read mark among them, leaves the count as it stands. The read mark is a third put of this case. |
| 11 | `a_live_lease_answers_lease_held_ahead_of_the_bound` | `LeaseHeld` answers ahead of `RestartBound`: a claim against another worker's live lease writes no note, whatever the count. |
| 12 | `a_step_racing_the_refusal_wins` | The note's commit checks the task's version, so a step that commits between a refused claim's read and its commit wins: the next attempt reads a count of zero, and no note stands. |
| 13 | `status_lists_a_task_at_the_bound_until_its_cancel` | `status` lists each claimable task at the bound as a standing alert of the kind `restarts` that names the task, by a walk of the claimable index, until the task is cancelled or a step sets its count back. |
| 14 | `seeking_passes_claim_behind_a_full_page_at_the_restart_bound` (new) | A task at the bound stays in the claimable index, and a seeking worker reads behind a page whose every claim is refused: with a page of 64 it claims an eligible task behind 64 tasks at the bound with no cancel, at one idle pass a page ahead of each grant. |

Owed sentences that no case of the fourteen holds:

- The alert's code, text and id frame (the core's unit case) and the binary's line (the render case).
- The stored form: two goldens, the field list and the round trip, all changed pins (CL-14).
- The whole order of `claim`'s answers (CL-9), and the simulation rig's class for the two new answers.
- The limit under a failing blob store: the claim answers `Unavailable` and grants nothing, and on #82's worker such a task at the head of the index holds a seeking worker.
- That `status` writes no note of this kind, against decision 71's sentence on a second run printing the alert as recorded.
- The figure 8 beside its measurement: the greatest run of grants in the workspace's tests is 5.
- The published sentences PR1 ends: #53's "A paused store still claims tasks and commits steps" and its property that a pause changes no other verb, where it names claims; #72's OQ2; #82's "`claim` does not refuse under a pause"; decision 70's "No other verb reads a pause".
- That the Quint model states no pause and no count.
- That a row which changed and holds no pause grants on the next attempt: the kernel's attempt loop reads again after a conflict, the store's row has two writers, `pause` and `resume`, and the whole cost of a claim that answered `Paused` from the conflict alone is one refused claim.

## Fault and state map

| Fault or enabling state | Records that need it |
|---|---|
| A kill at each stop point of a first start's set-up | SV-05, SV-10 |
| A kill at or after the append's return, before the answer | EI-1, EP-3, SV-30 |
| A kill after a payload put, after the chunk's commit, after the acknowledgement | EI-8, EI-9 |
| A kill before or after `bind` | EI-15 |
| A kill inside a commit, a put, an append or an acknowledgement | EI-21 (a commit of the record store), EI-23 (a put of the blob store). The spool's own cases kill at the return of an append and of an acknowledgement (EI-1); no named case kills inside a call of the spool (CQ-12) |
| A kill after the append's return; a kill between a claim and the finishing step; a kill after the finish; the stop signal | EK-3, SV-28, SV-30 |
| A kill of the holder at the destination's hook, after an accepted write | EE-4, DR-7, DR-9 |
| A root that holds no connection record, as a kill ahead of the connections writer's call leaves it; a refused commit of the writer | JN-2 |
| A kill between the health file's write and its rename; a write of the file that fails | SV-25 |
| A pause planted between a verb's read and its commit | EK-12, CL-2 |
| A pause before a step, over a claimable task, after a claim, ahead of a load's stepping | CL-4, EI-15, SV-19, SV-22, LD-5 |
| A step planted between a refused claim's read and its note's commit | CL-11 |
| A failed read of the store's row; a row of another shape | EK-12, CL-1, SV-19 |
| A failing blob store; a quarantined store handle | EI-21, EI-23, CL-11, SV-23 |
| A stale holder's late step, after a takeover | EK-7 |
| A second process over one root | none (CQ-17) |
| A busy, full or failed spool | EI-2, EP-3, EP-14, SV-23 |
| A lost answer of an accepted write at the destination | EE-4, DR-7, DR-9 |
| A lost answer to a caller (a closed connection, the front's time limit) | EP-5, EP-8 |
| A moved store clock: past a lease, past the staleness bound, across the alert period | EK-3, EK-16, SV-22, SV-30, DR-5, DR-7, LD-5 |
| A host clock that steps back; a short read of the random device | EK-3, SV-28 |
| A full page of 64 tasks at the restart bound | EK-20, CL-16, SV-21 |
| Eight grants with no step; a task at the bound under a live and an expired lease | CL-8, CL-9, CL-13 |
| A hostile request: a head over a bound, a framing fault, a near-miss pair, a declared body, slow bytes | LS-3, LS-6, LS-7, GT-3 |
| Silent peers, a ninth connection, a handler that panics | LS-6 |
| A peer with no certificate (a direct caller, the deployment's probes) | LS-9, GT-2, SV-27, JN-4 |
| A client that offers the session of an earlier connection | LS-9 |
| A certificate that does not verify (another authority); one that verifies and equals no certificate of the bundle | GT-6 |
| A planted, repeated or malformed principal header | GT-8 |
| An unwired gate; bypass-shaped variables | LS-1, SV-27, GT-5 |
| A start of the built binary with no reference | SV-27, JN-4 |
| A reference that is absent, malformed, slow or answers a refused value | LS-10, SV-27 |
| A hostile body at the intake or the operator endpoint | EP-1, EP-7, EP-14 |
| A repeat of an `id`, with the same or other bytes | EI-8, EP-5 |
| An empty publish set | SV-10 |
| A partial last line in the sink; an unreadable sink | EE-10, EP-13 |
| The order of cancel, completion and timeout; an early completion | EK-18, DR-6 |
| A leftover of a cut set-up; 8 leftovers; a `data` with a part missing | SV-05 |
| A refused command line or pair; a word a later pull request adds | SV-02, EP-7, JN-4 |
| A directory a command does not own; a world-writable parent | LD-4, DR-1 |
| A reading that is not finite; a failed workload; a recovery left out | LD-3, DR-2 |
| No check of this increment plays it: a power cut or a lost writeback; a kill inside a call of the spool; an exhausted source | EI-1, EI-2 (CQ-12) |

## Existing checks and the pins that move

"Moves" means the pull request must change the test for the workspace to build or pass.

| PR | Test or pin | What happens | Status |
|---|---|---|---|
| PR1 | `a_pause_changes_no_other_verb` and its script (`tod-kernel/tests/acceptance_p8_alerts.rs:1501`, `:516`) | moves: three claims under the pause and the read table (EK-12, CL-4) | read |
| PR1 | `paused_chain_sends_nothing_and_resumes` (same file, `:1290`); `denial_names_the_rule_and_what_is_allowed` (`tod-kernel/tests/acceptance_p6_denial.rs:874`) | move: their claims go ahead of the pause | unaudited |
| PR1 | `over_cap_is_refused_and_puts_no_hold` (`tod-kernel/tests/acceptance_p5_cap.rs:776`) | moves: the lease goes ahead of the forged store row (CL-1) | unaudited |
| PR1 | `wake_context_projects_task_record` (`tod-kernel/tests/acceptance_p3.rs:1526`) | moves: the count differs across a takeover (CL-6) | unaudited |
| PR1 | `task_plain`, `task_full`, `nine_records_keep_the_plain_form`, `task_builds_empty_and_full` | move with a decision entry (CL-14) | unaudited |
| PR1 | `the_four_kinds_keep_their_codes_and_texts` (`tod-core/src/records/alert/tests.rs:153`); the render match over `Alert` (`tod/src/render.rs:63-76`) | gain the fifth kind and the `restarts` line (CL-12, CL-13) | unaudited |
| PR1 | `CLAIM_CALLS`, the contended claim's arithmetic, `every_other_error_takes_the_wildcard_arm` (`tod-sim/src/roles/mod.rs:614`, `:1413`, `:1440`) | move: four port calls a plan, and both new answers classed as refused (CL-9) | unaudited |
| PR1 | #82's relay of a pass's errors (`tod-kernel/src/worker/mod.rs` (#82)); `is_refusal` (`tod-kernel/src/tasks/mod.rs:41`) | gain both new errors; the seek stays, since it already moves past each (CL-9) | unaudited |
| PR1 | The two sealed files (`tod-core/tests/invariants.rs`, `integrity_i7_i8.rs`) | bytes and results stay; each claim reads one more row | `expiry_judged_by_store_clock`, `stale_fence_refused` (EK-7) and `first_settlement_wins` read, the rest unaudited |
| PR1 | `status_commits_nothing`; `pause_racing_a_bind_wins`; #82's seeking case (EK-20) | stay; the first must hold with `status`'s new walk | unaudited; unaudited; read |
| PR1 | The helper `assert_refused` (`tod-kernel/tests/support/refusal.rs:36`) | fits `Paused`; cannot hold the first `RestartBound`, which commits a note | unaudited |
| PR2 | `kill_at_each_cut_of_the_hand_over`; `append_is_durable_before_it_returns` | stay; hold EI-1, EI-8 and EI-9 under the service's wiring | read |
| PR2 | The adapters' own kill cases: `kills_at_three_sites`, `a_kill_leaves_a_payload_whole_or_absent`, `ack_is_old_or_new_and_releases_nothing_early` | stay; hold EI-21, EI-23 and the acknowledgement of EI-1 | read |
| PR2 | The lone-store cases (`tod/tests/mix.rs:718-776`); the file destination's cases (EE-10) | stay; the two store functions gain a form that takes the clock | read in part; read |
| PR5, PR6 | The binary's repeat cases for `pause`, `resume`, `cancel` (`tod/tests/acceptance_p8.rs:1508`, `:1527`, `:1993`); the benches' cases (`tod/tests/burst.rs`, `recovery.rs`, `mix.rs`) | stay; hold the repeat rules of EP-8, and EE-20 | unaudited |
| PR2 to PR8 | `usage_errors_print_nothing` (`tod/tests/acceptance_p8.rs:2010`); `every_other_line_is_usage` (`tod/src/cli.rs:133`) | the existing usage line keeps its bytes; each new word of PR6, PR7a, PR7b and PR8 answers a usage line of its own; from PR2 to PR7b one more line of each holds the guard of SV-02 | read; unaudited |
| PR7b | The destination port's two suites; `uncertain_write` (`tod/tests/publisher.rs:655`) | the suites must pass over the hooked form (DR-9); the case stays (EE-4) | read |
| PR8 | The goldens of every kind (`tod-core/src/records/form/tests.rs:486`) | stay from the end event on (JN-3) | unaudited |

## Rules and their records

Each rule is stated whole here; the specification's body states it in short.

- R1. `tod serve --mode shadow [--bind ADDRESS] --port PORT --destination private --region REGION [--secret NAME]` is accepted, with `--secret` present, empty or absent; it is never resolved. Every other line ends at status 2 with one usage line on standard error before any path is touched: another mode, the destinations `publish` and `test`, a bind address that is neither loopback nor private, a malformed value, an unknown word. The parse reads no environment and no path.

  Records: EE-24, SV-02, JN-4.

- R2. Everything the service writes stands under `var/tod` of the root. A first start makes the two stores, the spool and the sink; a later start opens them; a cut start is redone whole; a root that once read healthy is never rebuilt (D10).

  Records: EE-10, SV-05, SV-14.

- R3. Set-up stores the blob of no bytes in the compartment of the scope of the source `intake`, then that scope and the source's cursor in one commit. Every start calls #192's connections writer. In the service's first form every feed's events stand under the source `intake`; a job that needs its own worker adds its own source.

  Records: SV-10, JN-2.

- R4. `var/tod/health.json` holds one line, one JSON object. Its `status` reads `starting` from a start's first write, `healthy` once the stores, the spool and the sink are open, the listener's key, its certificate and the trust anchor are in memory and the listener is bound as asked, and `unhealthy` with a `reason` otherwise. The file is replaced by a rename, and only when `status` or `reason` changes.

  Records: SV-23, SV-25, SV-27, JN-2, JN-4.

- R5. Ahead of `healthy` a start makes the reads of its three references and no other call over the network; each read ends inside 5 seconds. With every read answered, a start reads `healthy` about 3 seconds after the process starts on a host of the deployment's class, measured in PR8's stages.

  Records: SV-25, SV-27, LS-10.

- R6. A stop signal ends the process. A kill of the process at any instant is recovered by the next start with no step of a person. Limit: the record store refuses a main file with a cut page, which a kill leaves only under a file-size limit or an engine page larger than the kernel's write unit.

  Records: EI-21, EI-23, SV-05, SV-23, SV-30.

- R7. A run is the fixed pair of requests of D1. It leaves an event `Handled` and a task `Done` and no operation, wait, note or trace entry of a run's choosing. A run starts no model call, no tool call and no child process, and a deployed run requests no effect.

  Records: SV-10, SV-16, SV-21.

- R8. A claim under the store's pause, or across a pause that committed behind the caller's read, is refused and changes nothing. Every command of the binary that steps a worker does so through one step function that reads the store's scope row first.

  Records: EK-12, EI-15, CL-1, CL-2, CL-4, CL-9, SV-19, LD-5.

- R9. A task takes at most 8 grants with no committed step between them; the claim that would be the ninth is refused, and one alert names the task. The service also calls `raise_alerts` on a fixed period of store time.

  Records: EK-16, EK-18, EK-20, CL-4, CL-6, CL-8, CL-9, CL-11, CL-12, CL-13, CL-14, CL-16, SV-22.

- R10. *Safety, under a kill at any instant:* a delivery whose append returned is never lost, one event stands for a delivery key and one task for an event, and no effect is written twice. *Liveness, on a running service whose store is not paused:* the event becomes one task whose run ends, provided the task stays under the restart bound; after a kill between a claim and its finishing step the successor is granted once the store's clock passes the dead lease (30,000 ms) plus at most one idle period.

  Records: EK-3, EK-7, EI-1, EI-8, EI-9, EI-15, EI-21, EI-23, EE-4, SV-16, SV-21, SV-28, SV-30, EP-3, EP-5, DR-7, DR-9.

- R11. No code that a run wrote or fetched executes: the fixed run is the host's own code, `tod` holds no dependency on the child-process runner, and no other peer can be given to the service's entry. This holds #72's rule S12 once a command runs a worker.

  Records: SV-16.

- R12. Under `--mode shadow` the wiring constructs a closed, listed set: the record store, the blob store, the spool, the sink file, the health file, the in-memory runner with the fixed peer, the core's in-memory stand-ins for the model, the sandbox and compute, the host's clock and entropy, the listener with its gate and the reader of referenced values. No member writes to a destination, every path a member writes lies under `var/tod` of the root, and the reader is the one member that reaches outward, at start alone. Every admitted effect goes to the sink. A test holds the set, the paths and the file system around `var/tod`, with a control that must fail.

  Records: SV-02, SV-10, SV-14, LS-10.

- R13. One listener serves the four endpoints over TLS on the address and port given; `--bind` defaults to `127.0.0.1`. No endpoint, process or session stands for a scope.

  Records: LS-1, LS-3, LS-6, LS-7, LS-9, JN-4.

- R14. The gate admits a request only on a connection where the TLS library verified the managed front's client certificate and its bytes equal a certificate of the referenced trust anchor, with an exact action and exactly one principal value. Authorization per action is IAM's, at the front. The actions are `intake`, `health`, `reports` and `operator`.

  Records: GT-3, GT-5, GT-6, GT-8.

- R15. Every refusal of the gate is status 403 with 0 bytes and no header that names a reason, given before a byte of the request's body is read. The deployment's anonymous and forged probes read it.

  Records: SV-27, LS-3, LS-7, LS-9, GT-2, GT-3, GT-6, JN-4.

- R16. A gate with no trust anchor refuses every request, and its listener binds `127.0.0.1` whatever `--bind` says; the health file then reads `unhealthy` with the reason `gate`. The gate holds no test bypass.

  Records: SV-27, LS-1, GT-5, JN-4.

- R17. No log line, error value, health field or record holds a credential value, a header value of a request, a payload byte or the listener's key; the key lives in memory alone. No file that the service writes as text holds a payload byte in clear. Limit: the stores and the spool hold event payloads in clear, in files of mode 0600 under directories of mode 0700, so a credential quoted in an event's body stands on the host's disk.

  Records: EE-10, SV-25, LS-10, GT-8, EP-14.

- R18. `POST /v1/intake` takes one event and answers 202 after its append to the spool is durable. A repeat of an `id` is accepted again, the kernel stores one event, and the first stored body stands.

  Records: EI-1, EI-2, EI-8, EP-1, EP-3, EP-5.

- R19. `GET /v1/health` answers the health document with the steady-state figures; `GET /v1/reports` the sink's lines; `POST /v1/operator` reaches `status`, `pause`, `resume` and `cancel` through the binary's existing parser and runner and nothing else.

  Records: EK-12, EK-16, EK-18, EE-10, EE-24, CL-13, GT-2, EP-7, EP-8, EP-11, EP-13, DR-5.

- R20. `tod drill NAME --destination test --json`, for `stop-intake`, `cancel-wait` and `kill-after-accept`, plays its fault over real adapters in a directory of its own and prints one JSON line with `result` and `seed`. It exits 0 whatever it found; a seed replays in a repository test; the live root is never opened (D15).

  Records: EK-16, EK-18, EE-4, EE-24, DR-1, DR-2, DR-4, DR-5, DR-6, DR-7, DR-9.

- R21. `tod load NAME --json`, for `burst`, `concurrent`, `growth` and `recovery`, runs an existing workload in a directory of its own and prints one JSON line with `figures`. A load prints no number that nothing measured (D16).

  Records: EE-20, EE-24, LD-3, LD-4, LD-5.

- R22. The listener, the reader and every network crate stand in adapter crates behind default features of `tod`; crates of the layers `core` and `port` gain no dependency; `tod` implements no port trait (#1, C2). Outside PR1 no core or kernel source file changes.

  Records: SV-28, LS-10.

- R23. The repository's checks pass at each head. Both sealed files and the test of invariant 11 keep their bytes and their results.

  Records: CL-9, CL-14, JN-3.

- R24. Each ticket states the measures its paths feed, read on base and head; PR2 and PR5 name their optimization follow-ups.

  Records: EE-20, LD-3 (the measures' definitions); each ticket states its own readings.

- R25. No file, commit or issue names an account, a host, a region's internal name or a credential, and no pull request adds a file under `.github/`.

  Records: none; the repository's checks on public text observe it.

- R26. **Stop conditions.** An implementer stops that part, reports it and works on the rest when: a byte of a sealed file or of the test of invariant 11 would have to change; a core or kernel source file would have to change outside PR1; `tod` would have to implement a port trait; a crate of layer `core` or `port` would gain a dependency; a dependency beyond those the specification lists is needed, or one fails the dependency check; a test would need a call to the platform, a listener off loopback, a sleep or a wall-clock bound; a planted defect turns no case red; a first bench reading on the head is worse than its base; or the ticket passes its bound. No assertion, bound or check is weakened to make a run green.

  Records: DR-2, JN-4; each record's Falsifier line names a planted defect that must turn a case red.

- R27. **The security policy's rules** that PR2 to PR5 and PR8 are held to, quoted in each ticket: "A listener binds to 127.0.0.1, or to the private network of the deployment"; "A host or bind setting defaults to `127.0.0.1`"; "Every endpoint of Tod authenticates its caller. Between services and AWS APIs the mechanism is SigV4 with IAM, and authorization is checked per action beside the caller's identity"; "A gate whose verifier is unwired rejects every request, and a test bypass stays off unless a variable named for its purpose ... turns it on in a test"; "A fail-closed gate binds to 127.0.0.1 until its verifier is wired"; "Tod's code mints no secret of its own and implements no authentication protocol of its own"; "a configuration names a secret by its reference"; "Secrets stay out of prompts, records, command lines, logs, traces". Its check before a change is done: a search of the repository, beyond the diff, for `0.0.0.0` and `[::]` binds, wildcard binds, `listen(`, `--host`, port mappings and weakened authentication, each hit loopback, private, gated or fixed; and a process the implementer started shows its listener on `127.0.0.1`.

  Records: SV-02, SV-27, LS-1, LS-10, GT-5, GT-6, EP-14, JN-4.

## Portfolio evaluation

The fresh evaluation's synthesis stands here as it was written.

This evaluation read the catalog's 71 records, its fault map, its rules and its table of merged records in fresh context, against the specification's seven risks, the seams its body names, the code at `e895eac` and #82's pull request at `39610c3`. It built and ran nothing. It judged the set, and it audited no existing test, so CQ-14 stays open. It found 8 gaps, 26 refinements and 6 biases.

- **Harness fit.** The records fit their seams: PR1's are single-thread cases with a planted commit, the kill records are failpoint cases over real adapters, and the gate, the parsers and the verdict are tables over pure functions. Two routing notes go to the test strategy. The tables over hostile input (LS-3, GT-3, GT-8, EP-1, EP-7) list near misses by hand and suit generated input beside the table. No harness that explores schedules holds PR1's two rules.
- **Coverage balance.** Risks 1, 2 and 4 hold the most records. Risk 7 has the thinnest evidence: two records, no fault, and a check that cannot see the order of commits it asserts. Risk 3 rests on SV-14 alone. 65 records are safety and 6 are liveness; 69 checks are `always`, and 6 records carry a `sometimes` or a `reachable` clause.
- **Implementability.** Six checks cannot be made as written at their seam (SV-30, JN-2, JN-3, EP-3, LS-10, GT-6): two of SV-30's five kill points lie inside one pass of #82's worker, the built binary holds no stop point for JN-2, JN-3 asserts a history, EP-3's 503 over the real spool waits out the adapter's 5,000 ms, LS-10's deadline needs a parameter, and a TLS 1.3 client sees GT-6's refusal only after its own handshake returned.
- **Vacuity.** No `sometimes` or `reachable` clause restates the negation of an invariant. Ten checks can pass without their enabling state (SV-19, EP-11, LS-9, EP-1, SV-16, SV-23, GT-2, GT-5, EK-3, JN-2). Five falsifiers pass the same check as their witness (JN-3, DR-9, LD-5, DR-4, SV-14). SV-22's check is false for most step schedules. SV-23 and SV-27 name a semantics that does not fit their state.
- **Gaps,** each with the discovery that closes it:
  1. A second front (risk 1). The host authenticates a certificate, and a second API of the platform's gateway that presents the same certificate sets any principal. Discovery: read which principals of the platform may attach the front's certificate to another API, and add the open question with its host-run line.
  2. The binary's own settings (risk 1). `TOD_TEST_REFERENCE_CLIENT` replaces the program that answers the key and the trust anchor in the built binary, while LS-10 says the client stands at a constant path. Discovery: list every environment value the binary reads at PR8's head and what each can change about admission, and say how a deployed process shows that the setting is in use.
  3. A kill inside a call (risk 2). Every kill of the fault map falls between two calls of a port or of the system; the merges of EI-21 and EI-23 removed the claims on a kill inside a commit and inside a put. Discovery: read the three adapters' own kill cases and restore them as implemented claims.
  4. A second live process over one root, and with it a stale holder's late step (risks 2 and 5). No record names the fault, and the fence's refusal lost its record in the merges of EK-7 and EI-17. Discovery: decide whether a start takes a lock on the root, add its row to SV-27, and restore the sealed fence case as an implemented claim.
  5. A failed write of the health file (risk 5). On a full disk the stores fault and the file cannot be replaced, so the last `healthy` stands under a dead pid. Discovery: list the errors of each write of the file and the process's act for each, and read how the deployment's reader uses `pid` and `at_ms`.
  6. Writes the shadow case cannot see (risks 3 and 1): a file written and closed outside the listed tree, each write of the reader's child, and a link planted under a `var/tod` that another account can write. Discovery: list each path-taking call and engine setting in the wiring's closure, and decide what a start refuses by type, owner and mode.
  7. Peers with no certificate that hold the pool (risk 4, from the wildcard pass). 72 silent connections fill the 8 workers and the 64 places, and the front and the operator's `pause` are then closed out. Discovery: play that load against one verified client, and state the wait as a limit or bound it.
  8. A stored shape after the end event (risk 7). A later change that edits a golden together with its encoder passes every check. Discovery: list the stored shapes outside the record goldens and choose an observer across heads.
- **Biases,** each for a person's judgment:
  1. Toward the repository's own peer. Every check of the gate and the reader uses a certificate, a header and a client program that the test made; what admits a caller on a host stands in CQ-1 to CQ-5 with one latest point, PR8's host run.
  2. Toward a kill between two calls. A power cut is a stated exclusion; a kill inside a call is excluded without a statement.
  3. Toward the proposed record in a merge. 33 implemented claims became witness lines. Of the ten that matter most to risks 1 and 2, five can now pass without the fault the claim named, three keep their check in part and two keep it whole.
  4. Toward one head and one instant. No record holds a store written by one head and opened by the next, a start with a changed reference, or a source near its last position.
  5. Toward `always` over hand-built cases. Six records assert that a state occurred; for the others a case that builds the state is the only evidence that it did.
  6. Toward planted interleavings for PR1's two races. The simulation has no writer of a pause and reaches no ninth grant, so its seed runs say nothing of R8 and R9.
- **Refinements.** 26 records take new text in a check, a fault or a witness line: LS-9, GT-5, GT-2, EP-14, LS-10, GT-6, SV-30, SV-16, EP-1, EI-9, EP-3, SV-14, SV-05, SV-19, CL-1, SV-23, SV-27, EP-11, SV-22, JN-2, LD-5, DR-4, DR-9, JN-3, LS-6 and EK-3. None changes what a rule means; each makes a check observe the state or the fault its record already names.

**Disposition.** The synthesis was written over the catalog as it stood, with 71 records. What was done with each finding:

- The 26 refinements: applied to the records named. EP-3's is applied without its leg over the real spool, which would wait out the adapter's 5,000 ms; the unit case of the map holds the 503. Where one touched the three references, the rule of equal bytes, the listener's socket, the reader's home, the injected wait or the cut states of the connections writer, the line follows the specification.
- Gap 1: the open question CQ-16, beside CQ-1; no new record.
- Gap 2: the binary holds no test setting. The entry takes the client's path as an argument and `main` passes one constant, so the environment holds the three references alone (SV-02, GT-5, LS-10, JN-4).
- Gap 3: EI-21 and EI-23 stand again as implemented claims, with their kill cases read, and the fault map holds the row. The spool's own cases kill at a call's return, so a kill inside a call of the spool stands in CQ-12.
- Gap 4: this increment adds no lock on the root (CQ-17), and EK-7 stands again with the sealed fence case read.
- Gap 5: SV-25 states the failed write as a limit.
- Gap 6: the open question CQ-18.
- Gap 7: LS-6 states the limit; with eight workers that accept, eight silent connections hold them.
- Gap 8: the open question CQ-19.
- The six biases: each is stated above for a person's judgment; none changed a record.
- CQ-14's latest point stands at the mutation stages of PR1's and PR8's lanes.

**Changes after the evaluation.** The catalog was then reduced, and the synthesis above still names what it read. EP-16 was folded into the four endpoints' checks, which leaves 73 records. No case has a run request an effect through the service's loop (SV-10, SV-14, SV-30, EP-13). SV-30 keeps the three kill points that the loop's hooks reach. The listener holds eight workers that accept and no queue (LS-6, LS-7); its resumption case is one second connection (LS-9). The gate judges no form of the principal's value (GT-8) and keeps two refused certificates (GT-6). The connections writer's case starts over a root with no connection record (JN-2), no case reads `docs/decisions/` (JN-3), and the built binary is read for its line and an unhealthy start alone (JN-4). PR1 holds fourteen cases (CL-2, CL-6). The last section lists each check that left with the evidence that brings it back.

## Open questions of the catalog

- CQ-1. Does the managed front present its generated client certificate on its private integration, and does its TLS session end at the host's listener? One certificate that the gateway generated was read on 15 December 2026: self-signed, X.509 version 3 with no extension, an RSA key of 2048 bits, valid 365 days. A research build outside the repository showed the TLS library verify a certificate of that form as its own trust anchor. Affects GT-6, SV-27. Latest point: the first deployment's host run.
- CQ-16. Can a second front present the front's certificate? The platform keeps a generated client certificate as a resource of the account and region, outside any one API (https://docs.aws.amazon.com/apigateway/latest/api/API_GenerateClientCertificate.html), so another API of the same account could present it and set any principal. This is an inference from that page; nothing was tested, and the rule of equal bytes does not close it. It is closed by the deployment's bound on who may change the front. Affects GT-6, GT-8. Latest point: the first deployment's host run.
- CQ-2. What value does the front put into the principal header for a role's session, and does it replace a caller's header of the same name in any letter case? Affects GT-8. Latest point: the first deployment's host run.
- CQ-3. Does the front send `Content-Length` on every request, pass the host's status and body through unchanged, and reach one path with each method? Affects LS-3, GT-3, EP-3. Latest point: the first deployment's host run.
- CQ-4. Do the head's bounds of 16 KiB and 64 headers hold what the front forwards? Affects LS-3. Latest point: the first deployment's host run.
- CQ-5. Does the platform's client read a sealed value with the host's instance role inside the reader's bound, and write no file outside its home `var/tod/client`? Affects LS-10, SV-27. Latest point: the first deployment's host run.
- CQ-6. Does a start read `healthy` about 3 seconds after the process starts? Affects SV-25, SV-27. Latest point: the first deployment's host run.
- CQ-7. Closed: an unwired listener asks no peer for a client certificate, since the TLS library builds no client verifier from an empty bundle. LS-9 is scoped to a wired listener, and SV-27 states the unwired one.
- CQ-8. Four behaviors of PR1 have no planned case: the listing's end by a step (CL-13), `NotLeased` against the bound (CL-9), a settlement or a cancel that sets the count to zero (CL-6), and, left out by decision, a store's row that changed and holds no pause (CL-2). Latest point: PR1's mutation stage.
- CQ-9. Closed: the shadow case admits outside `var/tod` one read-only descriptor on the system's random device and, from PR3, the listener's socket (SV-14).
- CQ-10. Closed: `leases_held` reads 0 or 1, derived from the phase the step function follows (SV-19, EP-11).
- CQ-11. Closed: the drill writes a marker file named `drill` into its directory, and the holder opens a directory only where that file stands in it (DR-1).
- CQ-12. No check of this increment plays a power cut, a lost writeback, a kill inside a call of the spool or an exhausted source. Affects EI-1, EI-2, SV-05, EP-3. Latest point: the first power-loss run of a later increment.
- CQ-13. Closed: the operator's body bound is 4,096 bytes (LS-3).
- CQ-14. The checks marked `unaudited` were not judged for strength, and the fresh evaluation audited none. Affects every "Existing check" line. Latest point: the mutation stages of PR1's and PR8's lanes, where a surviving mutant names a check.
- CQ-15. Two records rest on work that has not landed: #192's writer is read on its draft pull request (JN-2), and another open pull request changes the same two `Task` goldens (CL-14). Latest point: the later landing of each pair.
- CQ-17. Nothing stops a second `tod serve` over a live root: the deployment's unit starts one instance a root, and this increment adds no lock on the root. Limit: a second start writes `starting` over the live process's file, and two loops over one store make a stale holder, whose late step the fence refuses (EK-7). Affects SV-25, SV-27. Latest point: the first deployment's host run.
- CQ-18. The shadow case's two observers do not see three kinds of write: a file written and closed outside the listed tree, each write of the reader's child, and a link planted under a `var/tod` that another account can write. Routing note for the test strategy: an observer that the system's kernel enforces on the case's child sees closed files and children, and a listing does not. Affects SV-14, SV-25, LS-10. Latest point: the first deployment's exposure check.
- CQ-19. No observer holds a stored shape across heads: after the end event a change that edits a golden together with its encoder passes every check, and the spool's layout, the blob store's marker, the sink's line and the delivery key's derivation are each checked at one head alone. Affects CL-14, JN-3. Latest point: the first change of a stored shape after PR8.

## Records merged or left out

Reasons: **A** one property stated in two reports; **B** the implemented base that a proposed obligation restates, and whose check it moves or reuses; **C** parts of one surface that one check observes; **D** left out.

| Ids | Now in | Reason |
|---|---|---|
| EK-1, EK-2, EK-22, EK-24 | CL-9 | B: today's order of `claim`'s answers and the sorts of its errors |
| EK-4, EK-5 | CL-6 | B: the grant's one put and its conflict loop |
| EK-6 | CL-4 | A: `renew` reads no pause; the step's lease stands in EK-7, restored |
| EK-8 | CL-13 | B: the claimable index |
| EK-14; EK-17 | CL-12; CL-11 | B: the alert id's frame; the budget alert as the pattern |
| EK-23 | CL-14 | B: the pins CL-14 moves |
| EK-10, EK-11, EK-13 | EK-12 | C: the store's pause: its row, its writers, the check in a commit |
| EK-15, EE-17 | EK-16 | A: an onset is recorded once and listed |
| EK-19 | EK-20 | C: the seek |
| EK-21, EI-14 | EI-15 | A: a take-in under a pause binds nothing |
| EI-19, EI-20 | EK-3 | A, C: a lease expires by the store's clock; the bound stands in SV-30 |
| EI-3, EI-4, EI-5 | EI-2 | C: the spool's refusals, positions and failed handle |
| EI-10, EI-11, EE-18 | EI-9 | A, C: the chunk's commit and its recovery |
| EI-7, EI-12, EP-2 | EP-1 | C: observed by the intake's own check |
| EI-13, EE-16 | DR-5 | A: the intake's health read; the drill is its check |
| EI-16, EE-1, EE-2, EE-7, SV-09, SV-11, SV-12 | SV-10 | B, C: the registration and the facts its controls rest on |
| EI-17, EI-18, SV-17, SV-18 | SV-16 | B, C: the fixed run; the fence of EI-17 stands in EK-7 |
| EI-22, EI-24, SV-06, SV-07, SV-08 | SV-05 | B, C: the set-up by one rename |
| EI-25, SV-29 | SV-28 | B, C: the host's clock and entropy and the worker id they give |
| EE-3, EE-5, EE-6 | EE-4 | C: mark, lookup, unknown outcome, reconcile |
| EE-8, EE-11 | DR-9 | B: the suites the hooked form must pass |
| EE-9, EE-12 | EE-10 | C: the file destination's file |
| EE-13, EE-14 | DR-6 | B: a wait settles once; the drill is its check |
| EE-15 | EK-18 | A: `cancel_task` |
| EE-19, DR-8 | DR-2 | B, C: the verdict's oracle and its controls |
| EE-21, EE-22; EE-23 | EE-20; LD-4 | C: three benches, one acceptance; the scratch directory a load does not reuse |
| CL-3, CL-5; CL-7; CL-10; CL-15 | CL-1; CL-6; CL-11; CL-8 | C: one check holds both |
| SV-01, SV-03, SV-13 | SV-02 | C: the arguments and the admitted pair |
| SV-04, SV-15 | SV-14 | C: the shadow test |
| SV-20, EP-10; SV-24, SV-26; SV-31, EP-15 | SV-19; SV-25; SV-30 | A, C: the step under a pause; the health file; recovery |
| SV-32 | DR-7 | A: a dispatched effect is confirmed once |
| GT-1, GT-7 | SV-27 | A: the start's states |
| GT-4; GT-9; GT-10 | GT-5; GT-8; GT-3 | C: admission; the principal's reach; authorization at the front |
| LS-2; LS-4; LS-5; LS-8 | LS-7; LS-3; LS-6; EP-14 | C: one check holds both |
| EP-4; EP-6; EP-9; EP-12 | EP-3; SV-21; EP-8; EP-11 | C: the intake's answers; the wake; the operator's answer; the health read |
| LD-1, LD-2; LD-6; DR-3; JN-1 | LD-3; LD-5; DR-4; JN-4 | C: one check holds both |
| EP-16 | EP-3, EP-8, EP-11, EP-13 | C: each endpoint's check reads its own answer's members and headers |
| EK-9 | none | D: no rule of this increment rests on `next_work`'s first page; the worker's seek replaced it for claims |
| EI-6 | none | D: no check of this increment plants a foreign or a linked spool file |

Checks left out of this increment, each with the evidence that brings it back:

- A run that requests an effect through the service's loop, with its denial at dispatch, a sink line under the shadow observers, a kill while the operation stands `Dispatched` and a reports entry that a run wrote: the first scope that is granted a destination.
- The exact form of the principal's value: a table of roles on the host, or the first log line or record that holds the principal.
- Cases for an expired and for a server-only client certificate: a host run in which the listener admits one, or a change of the TLS library's verifier.
- A second protocol version and a control for the resumption case: a trust anchor that changes without a restart.
- The two kill points inside one pass of the worker, played through the service: a loop that holds state between a take-in and a claim.
- A pause and a resume planted together inside one claim: a third writer of the store's row.
- A kill around the connections writer's call, played at the entry: a state of #192's writer that spans two calls.
- A case that reads `docs/decisions/` for the end event: an observer of stored shapes across heads (CQ-19).
- The built binary's healthy start and its eight probes in a repository test: a fault in `main`'s own lines that a deployment finds.
- A queue ahead of the listener's workers, with a count of waiting connections: a host reading of connections that the system's backlog dropped.
