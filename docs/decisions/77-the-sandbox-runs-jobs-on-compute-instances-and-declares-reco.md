# The sandbox runs jobs on compute instances and declares recovery
Area: Ports

This entry redefines a provisional method of "Six ports are called at M0 and thirteen are provisional", as
#1's decision 7 asks of a redefinition, and adds methods to two provisional ports.

`Sandbox::submit` takes the instance as its first parameter: `submit(sandbox, correlation, command)` runs one
job of that instance under the correlation id. A new tool call made after its stored wait timed out runs in a
new instance under a new correlation id, while a retry of a submit whose reply was lost or timed out keeps its
id. A stale holder's late submit names its old instance; once that instance was released or its backend ended
it, the submit is refused where its id was never accepted, and an id accepted before answers `Duplicate` on any
instance. A second start method would leave two ways to start a job. The redefined `submit` forces three
changes in `conformance::sandbox::in_memory`: the suite function gains its `instance` parameter; the case builds
a compute adapter, provisions an instance and builds the sandbox with `InMemorySandbox::new(compute)`; and the
two command literals gain the version byte. The in-memory sandbox is built over an `Arc<InMemoryCompute>` and
derives no `Default`, so it departs from the rule of #8's ticket that an in-memory adapter derives `Default` and
has no `new`: its instances are the compute adapter's, and a sandbox without them has nothing to run a job on.
`JobLog`, `LiveInstance` and `Submission` keep the public fields with no constructor that the ticket's Scope
gives them, which departs from #8's rule that a value type has a constructor; each is a plain answer that a
caller reads field by field. The rustdoc of `Submitted` in `runner.rs` still says that the in-memory adapters
model only acceptance; this unit leaves `runner.rs` unchanged, as its ticket bounds it, so `Sandbox::submit`
states how the sandbox's result arrives and the unit that next edits `runner.rs` rewords that sentence.

The sandbox's module of `crates/tod-core/tests/conformance.rs` departs from "The two list files keep one form"
in two points. It holds four `#[should_panic]` cases beside `in_memory`, one for each control and each way a job
leaves the adapter's hold: a `#[should_panic]` case checks its panic message at the test's boundary, so each
such check is a test of its own, and each name still starts with `conformance::sandbox::`, the prefix the grader
filters on. It holds two module-level helpers, `job` and `ended_job`, because `in_memory` and the panic cases
share them; the helpers that only `in_memory` uses stand inside it.

The sandbox's suites depart from "A port's suite asserts what the port's own methods can set up". The ticket
fixes the seven steps of `conformance_recovery` and the signatures of both suites, so rules that the trait alone
can set up stand only in `conformance::sandbox::in_memory`: a workspace and a cache live with no job; a repeat
that answers `Duplicate` before its command is judged, across instances and after either instance ended; a
refusal of an ended or never-issued instance and of a byte 0 of another version followed by a later version
byte, each leaving the id free; a severed log read and submit that a reached authority would refuse; and log
reads at nonzero offsets of known output. A pass of the two suites does not establish these rules for another
adapter. They move into the shared suite with the first real sandbox adapter, beside the rules that need the
in-memory controls. The suite checks each kind's recovery against its first declaration on a second read,
after a job is accepted, and after each change in reach or instance liveness. A second fresh id in the outage
step lets the suite retry on the live instance after restore without consuming the id used to test refusal
after the instance ends.

Each suite function has fault controls in its port file's unit tests, as the record store's suites have. A
wrapper over the in-memory adapter counts the suite's calls by method and gives one call a wrong answer. The
control sweeps each call with the wrong answers listed for that method and expects a panic every time. A
separate compute case makes the first release report success while leaving the instance live. The tests
also pin what a clean run calls: 9 submits, 5 log reads, 24 recovery reads
and 24 probes (12 of a job, 6 of the workspace, 6 of the cache) for `conformance_recovery`, and 5 provisions (three
for the first owner, then two for the second), 24 `held` reads and 6 releases for the compute suite, so a step
left out fails a test too. The submit suite's control pins no count, since unit U1 changes the shared helper
`submits_once`. Both falsifiers of P5-RECOVERY stand as named controls: a sandbox that answers `Gone` to a probe
that did not reach the authority fails the severed step, and a backend whose `release` leaves the instance in
`held` fails the first `held` read after a release. A sandbox that runs an empty command, or one whose byte 0 is
0 or 2, fails the live step.

`Compute` gains `held(owner)`, the owner's instances that are neither released nor ended, each with its
`until`, in handle order; it compares no time. `provision` starts a new instance on every call, and after
`OutcomeUnknown` the caller finds an instance whose handle it lacks through `held`. `held` lists every live
instance of the owner, the unknown provision's once the backend has started it, and names no request, so the
caller accounts for every instance it lists; an empty read leaves open whether the failed call took effect or
will take effect later. A handle carries no backend: it names an instance only in the backend that issued it, and
each port that takes one judges it against its own backend. A backend ends an instance once its own clock
reaches `until`; an ended instance stays ended, its handle is never issued again, and it leaves `held`.
`InMemoryCompute` keeps a live map of each instance's owner and `until` and reads no clock; its controls are
`live`, `reap(now)`, which ends each instance whose `until` is at or before `now`, and `answer_unknown_once`,
after which the next `provision` starts its instance and answers `OutcomeUnknown`; where every handle is used,
that call consumes the arm and answers `Refused`, as an unarmed call does. The compute suite checks `held` of
both owners after every provision and release, and first asserts that neither owner holds an instance. Its
caller reserves both owners to the suite until the call returns and runs it on a backend that serves no workload
a wrong handle could name, since the cleanup releases every handle the adapter returned. The suite keeps an
instance in its cleanup list until `release` succeeds and both owners' `held` reads confirm the expected sets.
If a backend reports success without ending the instance, cleanup attempts the release again. After an
`OutcomeUnknown` provision the suite reads `held` of the owner once and takes each listed instance into the
cleanup before it reports the failed provision.

The sandbox's added rules:

- `submit` judges in this order: an authority out of reach answers `Unavailable`; an id accepted before answers
  `Duplicate`, whatever instance and command the repeat names; an instance that ended, was released or was
  never issued answers `Refused`; a command that is empty or whose byte 0 is not `COMMAND_V1` (1) answers
  `Refused`; otherwise one job is accepted and the answer is `New`. The key is the correlation id alone,
  across instances, and `sandbox` names an instance of the sandbox's compute backend. After `OutcomeUnknown` a
  job may stand under the id; a retry is judged in the same order, and one that succeeds answers `New` or
  `Duplicate`. The job's result arrives later as an intake event under the correlation id.
- The in-memory adapter reads the compute adapter's live set under its own lock, in the same hold in which it
  checks the accepted ids and inserts the new job, and reads it only for an id with no accepted submit. The
  ticket's Scope placed that read before the lock. That order admits two overlapping submits of one fresh id on
  one live instance, each reached, unarmed and with a valid command, with a release between them, that answer
  `New` and `Refused`: the first read the instance live before the release, the second judged after it, found no
  accepted id and refused the ended instance, and the first then inserted its job. No order of the two calls and
  the release gives that pair. Under the lock, every read and write of the sandbox's jobs for one call happens in
  one hold, so the call takes effect at its read of the live set; a release that lands after the read orders
  after the acceptance, and the job then reads gone, as a job of any released instance does. Overlapping submits
  of one id accept at most one job; under those conditions the pair answers `New` and `Duplicate`, or `Refused`
  twice, and a lost response can stand for an accepted job. The adapters' own methods that hold both locks
  (`submit`, `log`, `probe`, `append` and `finish`) take the sandbox's lock first and the compute adapter's
  second, and the compute adapter never takes the sandbox's lock, so those acquisitions form no cycle. Both
  adapters format no field in `Debug`, so a caller's formatter runs while neither holds a lock; code that a caller
  runs under its own locks stays outside this order. A unit test releases the instance immediately before
  `submit` acquires the sandbox lock. A liveness read before that boundary sees the instance live and admits
  the job; a read under the lock sees the release and refuses it. The test needs no thread scheduling, and
  the release hook is compiled only for unit tests.
- `log(job, from, max)` returns at most `max` bytes from offset `from` and `next`, the offset after the last
  byte returned: `Unavailable` out of reach, `Refused` for a job the sandbox does not hold (no accepted submit,
  or its instance ended) and for a `from` past the end, even with a `max` of 0, and no bytes with `next ==
  from` at the end or for a `max` of 0. Otherwise it returns at least one byte: the contiguous bytes from
  `from`, at most `max` of the output in that read's view, with `next` equal to `from` plus their count. A short
  read is allowed. An empty read with a positive `max` marks the current end of the output, which a live job can
  extend, and says nothing of whether the job has finished. A byte at an offset never changes.
- The resource kinds are a closed set, `Job`, `Workspace` and `Cache`, and `recovery(kind)` answers one value
  for each on every call. A job is `Reattach`; the in-memory adapter declares `Rebuild` for a workspace and
  `Recompute` for a cache.
- `probe(handle)` answers `Unknown`, `Gone` or `Live` and has no error channel, so no caller can map a failed
  probe to gone. An authority out of reach in the call is `Unknown` for every handle, and so is a probe that
  gets no valid answer from the authority, declined, lost or late. Reached, a job is `Live` while its submit was
  accepted and its instance is live, a workspace or a cache while its instance is live, and each is `Gone`
  otherwise. A handle of an issued instance that ended never reads `Live` again. A probe that answered gone
  closes nothing: a job id with no accepted submit reads `Live` once a submit under it is accepted, and a
  workspace or a cache of an instance not yet issued reads `Live` once the backend issues it. A probe changes
  nothing and stores no answer.
- The in-memory sandbox holds one armed fault: `fail_next_submit` and `lose_next_submit_response` each replace
  an armed one, and the next `submit` call consumes the arm whatever that call is. A severed call answers
  `Unavailable` and accepts nothing; a reached call under `fail_next_submit` accepts nothing and answers the
  armed kind, before a `Duplicate` or a refusal, and one under `lose_next_submit_response` judges as it would
  unarmed and answers `OutcomeUnknown`. A log read and a probe leave the arm for the next submit. `append` and `finish` act whether or not the authority is severed, change
  no job state, and panic, at their caller's line and after they drop the lock, for a job the adapter does not
  hold.
- Each function that matches over `ResourceKind`, `ResourceHandle`, `Recovery` or `Presence` carries
  `#[deny(clippy::wildcard_enum_match_arm, clippy::match_wildcard_for_single_variants)]`. On the pinned
  toolchain both lints fail the gate's clippy run on a wildcard arm that stands for one variant and on one that
  stands for two.
- `conformance_recovery(sandbox, instance, end, reach, run)` checks the declared recoveries throughout the
  seven steps as described above. It probes one handle of each kind, built from `ResourceKind::ALL` by an exhaustive match, and a job with no accepted submit
  while the instance is live, while the authority is out of reach and after it is back; after `end` ended the
  instance it probes the job, the workspace and the cache reached, out of reach and reached again. Its caller
  passes a reached authority; only `reach` and `end` change the reach or the instance during the call; no
  earlier submit to the adapter value accepted an id minted from `run`, no other caller submits under those ids,
  and no fault is armed. On a normal return it leaves the authority reached and the instance ended; a broken
  rule panics where it stands. `conformance` holds the same conditions on ids and faults, with the authority
  reached and the instance live for the whole call.
