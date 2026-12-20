# An event's payload is read in full before the event moves to Handled
Area: Kernel verbs

Ticket 384, an addition under packages 3, 4 and 6 of the specification (#52), behind their landed units, with two
changes of package 5 (#72): the worker's take-in and the walk of open tool calls that #288 added. Before it, the
kernel marked an event `Handled` with no read of its payload, so an event whose payload the blob store no longer
held was consumed and nothing said so: a step finished over it, a completion settled its wait over it, and the
walk answered `Ok` for a parked call whose stored command read absent.

**The guard.** `payload_stands` (`crates/tod-kernel/src/tasks/mod.rs`) reads the event's payload through the
kernel's blob store by `get` with the event's `compartment` and `payload_hash`, and compares `ContentHash::of` the
bytes with `payload_hash`. Bytes that hash to `payload_hash` let the move go on. `Ok(None)`, or bytes of another
hash, answer `KernelError::PayloadMissing`. A port error of the read answers `Unavailable`, the answer of every
failed blob call of the kernel. In both refusals the plan ends with that error, its transaction is not committed,
and the event keeps its row: `Pending`, at its version, with its binding as stored. `PayloadMissing` is answered
as a port's failure is, with no check of the task's version (`is_refusal` keeps its list).

**Where it stands.** The move is made at three places, and the guard is called directly ahead of each, for an
event the plan read as `Pending`:

- in `plan_leased`, for an event of a step's handled list, behind the event's own refusals (`NotFound`,
  `WrongTask`, the completion rule), with its own test of the event's status, since a listed event can stand
  `Handled` already;
- in `new_wait`, for the stored completion beside which a new wait is born `Completed`, on both roads: a step's
  wait request and `register_wait`. `completion_of` returns `Pending` events alone;
- in `settle_under`, for a completion that a settlement takes (`settle_wait`, the take-in's `settle_event`, and
  the further look behind a step or a registration), in its branch that puts the event, with its own test of the
  status, since that branch also takes an event that stands `Handled` and unbound beside an open wait.

An event that already stands `Handled` is not read: nothing moves, so nothing is guarded. A step that lists such
an event is legal and is not refused for its payload. A settlement that moves no event reads no payload. A
settlement by a completion that meets a wait already settled and a `Pending` event whose payload is lost answers
`PayloadMissing` and commits nothing, by the lead's ruling on the rig's judge of a kept answer. A step that
`plan_leased` refuses behind its handled list (the continuation rule, a finish's judgment, `TooLarge`) has made
its reads, and over a lost payload it answers `PayloadMissing` in place of that later refusal.

The read stands at the move, inside the plan, since which events a call moves is known only there. A plan can
run up to `ATTEMPTS` (eight) times in one call, and each plan that reaches the move reads again. An event that a
step lists and that its new wait takes in `new_wait` is read once in that plan, since the handled list then meets
it `Handled`.

**`retire` reads no payload.** The take-in's `retire` marks an uncorrelated pending event of a `Cancelled` task
`Handled` and keeps its bytes: the task's cancel is its cause, and a guard there would leave the event of a
cancelled task `Pending` with no verb that ends it.

**The walk names a parked call whose stored command is absent, and cancels nothing.** `serve_call`
(`crates/tod-kernel/src/tools/mod.rs`) answers `PayloadMissing` where the blob store answers `BoundedBlob::Absent`
for the stored command and the walk selected a parked task, even if another wait has since woken that task.
The take-in puts the wait's key into `lost`. Nothing else changes for such a call: no submit, no cancel and no
commit. The wait stays `Open` and
ends as a timeout at its deadline, and each later walk names the call again. On the waking pass's road
(`serve_gone`, under the task's lease) the task is `Running` and the answer stays `Ok`. The walk makes no cancel
there: `serve_call` reads the command only where an instance of the wait's limit stands, and beside a standing
instance a first submit that a stalled earlier holder still has under way can be accepted behind a cancel, so
that a call the run then makes again is a second job. The entry of #288 keeps the walk's cancel to the one state
that rules this out.

**The take-in hands its losses to its caller.** `TakeIn` gains `lost: Vec<Key>`: `Key::Event(id)` for a
completion whose settlement answered `PayloadMissing`, at both places where the take-in offers a completion
(behind the bind in `take_event`, and on the due page), and `Key::Wait(job)` for a parked call for which
`serve_parked` answered `PayloadMissing`; each key once, in the order met. Both completion places go through the
helper `settle`. `take_event` defers such a completion as it defers one answered `Contended` or `Unavailable`, so
the due page passes it by: one take-in offers a lost completion once and names it once. The worker keeps the
`lost` of its last take-in, and `Worker::take_lost` hands that list to a caller that steps the worker by `pass`
and leaves the worker's list empty. Each take-in replaces the list. `WorkerPass`, `PassKind`, `Turn`, `seek`,
`pass` and `worker/relay.rs` keep their bytes. On a run's road nothing is added: a refused step or registration
reaches the worker's caller as `Some(PayloadMissing)` in `Turn.refused`, and the relay tells the run `Invalid`.
The take-in's other dropped results stay dropped: none is a loss of a payload.

**Courses weighed.**

- A read of presence (`get_within` with a bound of 0) misses two forms of damage that keep the payload's row; a
  measurement over the earlier failing cases read 8 of 10 pass under one. The guard reads in full and compares
  the hash itself.
- A read at the hand-over of an event to a run covers the step alone; a read ahead of the plan reads the payload
  of an event that the call does not move; ids kept across plans save a read behind a conflict at the price of a
  set handed through five plan functions, and that read is a cost and no rule.
- Bytes of another hash answering `Unavailable`, as a failed read does, keeps such a loss out of the caller's
  list, so they answer `PayloadMissing`.
- A cancel of a parked call whose command is absent, beside a standing instance, can be followed by a first
  submit that was still under way; the walk names the call and cancels nothing.
- A field of `WorkerPass` would miss a take-in that another pass than the seeking one makes; a variant of
  `PassKind` is matched by every caller; a key inside `PayloadMissing` changes a variant that the kernel's tests
  match by name. The error's road is the take-in's own value and one kept list.
- A timeout in place of a lost completion would tell the run a result that a restore contradicts, so the worker
  does not substitute a timeout for that completion.

**Landed cases moved by the guard.** Each read red under the guard with its old expectation and moved in a
commit of its own, every other assertion kept.

- `crates/tod-kernel/tests/verbs.rs`: the helper `completion` stored a completion's row whose `payload_hash`
  named bytes no put held. Under the guard in `new_wait` three registrations read `Err(PayloadMissing)` where
  they ask `Ok(Completed)`: `registration_selects_the_first_event_of_an_inter_page_peer_commit`,
  `a_registration_finds_its_completion_past_a_full_page_of_another_tasks_events` and
  `a_registration_over_a_page_out_of_key_order_returns_unavailable_and_commits_nothing`. The helper now puts the
  bytes `b"x"`; no assertion changes.
- `engine::tests::the_fault_phase_hands_the_plan_the_rest_s_end_of_a_task_at_the_restart_bound`: its lap at seed
  450 reads `liveness-bound` (the taskless bound of 24 port calls) at each of the counts 7, 8 and 10, where the
  base passes; the other fifteen seeds of 2 + 64k pass. The walk takes the first sixteen seeds of 2 + 64k other
  than 450, so 1026 joins it. This narrows the case's claim by one seed, and the landed case names that seed. By
  the lead's answer to request `384-restart-bound-seed`, the move stands and the rig's taskless budget keeps its
  bytes in this ticket; at that lap the liveness phase makes 23 counted port calls for the one arrival, of which
  one is the guard's read, against 22 on the base. The case names the seed in the constant `AT_THE_BOUND` and
  asserts its lap as it stands under the guard, at each of the three counts: the failure `LivenessBound` with the
  judge's text at its bound of 24 port calls, and `liveness_calls` 23. The pin turns red where the rig's budget
  or its schedule moves, and the rig's own cycle then brings seed 450 back into the walk.
- `engine::tests::waves::a_delivery_past_the_bound_with_its_intake_term_fails_with_liveness_bound`: the passing
  leg makes 124 liveness calls where it made 123, `PLANNED + INTAKE - 2` in place of `- 3`; the failing leg's
  text stands.
- `engine::tests::waves::eight_deliveries_of_one_planned_key_finish_inside_the_bound_with_its_intake_term`: the
  slots' calls read `[57, 32, 0]` where they read `[57, 31, 0]`, and `liveness_calls` 89 where it read 88.
- `engine::tests::witness_table::a_forged_commit_earns_nothing_and_the_kernel_s_own_commit_counts_once`: at seed
  25 the retry answered `Refused(Conflict(Operation(..)))` with its flag `false`, where the case asks
  `Refused(Fenced(..))` and `true`; its searched twin now finds 601, and `SHARED_OPERATION_SEED` is 601.
- `engine::tests::work::a_lost_registration_reply_still_counts_the_durable_wait`: at seed 278 the grants read
  `[Proceed, Proceed]`, where the case asks `[Proceed, ApplyAndFail]`; its searched twin now finds 407, where the
  grants read `[ApplyAndFail, ApplyAndFail]`.

The figures of the two `waves` cases also stand in `215-claim-refuses-under-the-store-s-pause.md` (lines 58 to
67) and `28-a-run-that-plans-a-task-adds-its-intake-cost-to-the-liveness.md` (lines 25 to 29): under this change
the first case's passing leg makes 124 liveness calls and the second's slots make `[57, 32, 0]` calls, 89 in the
liveness phase. Those entries keep their bytes.

In `sim/seeds.txt` K02 reads red at its 44 lines and the plant of line 4 at 4. K03 passes 34 and 42 and the
further look without its fence passes 1351, each as at the base without the guard; their searches give 68 and
10115, which join the list. The lines 34 and 42 stay for K02, and 1351 for the replay set that the list's K02
heading names (seeds 0 to 63, 177, 199, 1351 and 1497). The line of seed 68 is held by no searched test: such a
test's premise would read an applied put of an operation in the state `Unknown`, and the rig's own cycle takes
that test.

**Limits.**

- A full read does not see a payload that the store loses behind the move, nor the payload of an event that no
  commit moves; and over the file adapter a payload of other bytes or with a damaged page answers the read with a
  port error, so the event stays `Pending` and the caller reads `Unavailable`, with no entry in `lost`.
- A call whose plan runs again behind a conflict reads its payloads again, at most `ATTEMPTS` times.
- A step that is refused behind its handled list has read its payloads; a finish that is refused as too large
  reads them at each claim.
- The first deployment's fixed peer registers no wait and makes no tool call, so with it the guard runs at a
  step's handled list alone.
- Nothing brings a payload back but the root restored as one unit; a repeat of a delivery puts nothing, and the
  three sentences of `226-a-chunk-s-new-payloads-are-stored-by-one-batch-put.md` on a chunk with no pending
  payload (its lines 132 to 133, 215 to 216 and 333 to 334) stand.
- The worker leaves a wait `Open` when its completion's payload is lost, even past the deadline. Another eligible
  completion with an intact payload can still settle the wait. The lost event stays `Pending`.
- `next_work` reads the due index with no cursor and offers a due wait's first pending completion with no read of
  its payload. A wait whose first completion is lost is listed with that completion at each call, and
  `settle_wait` answers that offer `PayloadMissing`; where each of the first `limit` due waits stands so, the waits
  behind them are listed at no call of that `limit`. A `Settlement::Timeout` offered to such a wait at its deadline
  still settles it `TimedOut`; whether a host offers one in place of the listed completion is the host's rule. A
  host keeps the fallback to a timeout where no completion is found or the offer answers `NotFound`,
  `NotCorrelated` or `WrongTask`.
- A wait is born `Completed` by the first pending completion of its correlation id in key order. Where that
  completion's payload is lost, `register_wait` and a step's wait request answer `PayloadMissing` and store no
  wait, even where a later completion of the same id reads whole.
- A lost `Pending` completion beside a wait that stands `Completed`, `TimedOut` or `Cancelled` stays `Pending`:
  each settlement that offers it reads its payload again and answers `PayloadMissing`, each take-in whose scan
  reaches it names it in `lost` again, and the source's pending count keeps it. A cancel ends the wait and leaves
  the event as it stands; a restore of the root ends it.
- The guard reads by `get`, and the port sets no bound of its own on a payload's size (entry 313, item 6), so each
  move reads its payload whole at its stored length. A bound of the guard's read waits for a payload bound that
  intake enforces, so that a legitimate long payload is never answered as lost.
- A parked call whose stored command is absent is named and not ended: the walk makes no cancel beside a
  standing instance, and the wait ends at its deadline.
- The list is the last take-in's alone, and a run's road carries no id.
- A lost completion that the further look of a step or a registration meets leaves that verb's answer as before
  (the look answers `Open`), and a later take-in names the event.

Left for later tickets: the put of a lost payload at a repeat of a delivery; the word a run is told for a port
failure inside the model path; a road by which a parked call whose command is lost ends early without a second
job; the service's line for `lost` and for a turn refused with `PayloadMissing`; the event's id on a run's road;
the put of an event that already stands handled; a stored command that holds other bytes or is longer than a
frame; a blob answer that names damage; and the take-in's other dropped errors.

**Landed sentences this change narrows.** Each keeps its bytes; line numbers are those of `da761b47`, and each
file is the same at `97f853ec`.

- What a step, a registration and a settlement mark or refuse. Each sentence below that has a verb mark an event
  `Handled`, bind and handle a completion, settle a wait by a completion, or list the verb's refusals now holds
  where the event is `Pending` with a payload that reads whole; over a lost payload the verb answers
  `PayloadMissing`, over a failed read `Unavailable`, and commits nothing:
  `11-the-reference-kernel-s-verb-bodies.md` (10: a verb's reads now include one blob read for each event it
  moves; 37: `PayloadMissing` also names an event's lost payload; 69 to 70; 81 to 86),
  `11-commit-step-refuses-two-steps-by-the-decision-panel-s-ruling.md` (16 to 17),
  `58-the-staged-finish-a-completion-beside-its-settled-wait-and-a.md` (21 to 22 and 94 to 96: the order of a
  step's judgments gains the read behind the completion rule; 99 to 103; 105 to 110),
  `58-a-park-takes-no-completion-that-its-step-leaves-unlisted.md` (7 to 8; 13 to 16; 21 to 22),
  `170-the-further-look-settles-under-its-verb-s-fence.md` (42; 51 to 52; 63 to 64; 67 to 70: the look's
  settlement can answer `PayloadMissing`, which the look reads as `Open`),
  `174-a-registration-puts-its-task-s-row.md` (9 to 10),
  `174-one-stored-bit-on-the-task-turns-a-park-behind-a-settlement.md` (99 to 100),
  `81-a-refused-or-unavailable-submit-is-a-second-writer-of-cancel.md` (34 to 35),
  `82-due-waits-resume-their-completion-search.md` (66 to 68: a due wait whose found completion is lost is
  neither settled nor timed out),
  `82-a-relayed-step-refuses-a-completion-beside-another-task-s-wa.md` (13 to 14),
  `313-the-blob-store-port-reads-within-a-bound-and-the-trace-path.md` (61: the kernel's blob reads now include
  the full `get` of a moved event's payload) and `216-the-limits-of-the-service-and-its-loop.md` (50 to 52: the
  loop leaves pending an event whose payload is lost, and ends 0).
- What the take-in drops and holds, and what the worker keeps:
  `82-the-take-in-binds-what-was-left-pending-and-retires-a-cancel.md` (10 to 14: a completion answered
  `PayloadMissing` is deferred and named in `lost`),
  `82-the-pending-count-bounds-each-source-s-scan.md` (17: a completion that the take-in binds and offers and
  whose settlement answers `PayloadMissing` counts in `bound` and `offered` and not in `settled`),
  `82-the-worker-is-a-value-its-caller-steps-and-its-relay-answers.md` (16 to 17: the caller also reads
  `take_lost`),
  `82-the-worker-keeps-the-submitted-run-and-each-source-s-scan.md` (12 to 14: the worker also keeps the last
  take-in's `lost`) and `288-a-stored-tool-call-whose-job-is-gone-is-served-again.md` (37; 50; 189 to 192; 224
  to 225: on the walk's road an absent stored command answers `PayloadMissing`, named in `lost`, where it
  answered `Ok`).
- The figures of the two `waves` cases: the two entries named above.

**The cost, and what the six measures show of it.** The guard adds one read of the blob store and one hash of
the payload to each event that a commit moves, on the serving path. The six measures cannot show it: the burst
driver, behind `burst_intake` and `oldest_pending_age`, handles no event; the recovery driver, behind
`recovery_throughput`, handles 512 events of 8 bytes each over an in-memory blob store; and the other three run
no guard read or count bytes, which a read does not move. So no time measure reads a handled event's payload
from the on-disk blob store, and each of the six is expected to read `same`.

The figures before, by the lead's ruling from an outside measurement at `97f853ec` (512-byte pages of a new blob
file; both stores on disk; one parking step that handles one event):

| Payload | The blob port's read | The hash |
|---|---|---|
| 1 byte | 4.6 to 5.1 microseconds | |
| 16,000 bytes | 32.7 to 33.8 microseconds, 32 reads of the file | 13.6 microseconds |
| 1 MiB | 1.67 to 1.70 ms warm, 2,064 reads; 5.1 ms behind a drop of the cached pages | 0.72 ms |

There, a handled event on `97f853ec` makes 0 blob reads, 7 record calls and 784 engine steps; with the guard it
makes 1 blob read of the payload's bytes and 11 more engine steps. Eight plans of one step at 1 MiB cost 19.2 to
19.4 ms against 1.0 ms. The six measures read `same` there under the guard at two places and at three, on both
clock forms of the drivers; the recovery driver with payloads on disk, which is none of the six, reads about 1.8
percent under the base at 16,000 bytes and about 19 percent at 262,144 bytes.

The builder's figures at the head, through `tod-blob-fs`, warm, one thread on one handle, 2,000 samples at 1 byte
and 200 at 1 MiB in each of three runs, the range of the medians: the guard's `get` with its compare costs 2.99
to 3.02 microseconds at 1 byte and 2.17 to 2.19 ms at 1 MiB; `get` alone 2.87 to 2.91 microseconds and 1.40 to
1.44 ms; the hash alone 0.13 microseconds and 0.72 ms. The adapter's `get` compares the hash once itself, so at
1 MiB the guard's own compare is about a third of its cost. The guard keeps its full read and its own compare in
this ticket; whether the compare can leave is a later change with its own measurement. A cold cache and a
loaded host were not measured at the head.
