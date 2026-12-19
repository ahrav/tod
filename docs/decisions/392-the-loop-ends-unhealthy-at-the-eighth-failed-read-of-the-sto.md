# The loop ends unhealthy at the eighth failed read of the store's scope in a row
Area: Service

Ahead of each seeking step the loop of `tod::serve::run::run` reads the store's own scope row, the record at
`ScopeId::STORE` on which the operator's `pause` stands. A failed read is a step that answers `Stepped::Unread`: the
worker was seeking, and the reading kernel's `store_scope_row` answered an error, which it does for a failed read of
the port, for a record of another kind at the key and for a row whose fields other than its two times differ from
`Scope::store`'s.

**The count.** `crates/tod/src/serve/run.rs` holds the constant `UNREAD`, 8, and `run::Faults` holds a count of the
steps in a row that answered `Stepped::Unread`, with one function that the loop calls behind each step: a step that
answered `Unread` raises the count by one, and every other answer sets it to nothing. `Faults::any` reads the count
last, behind the four handles, and answers true where it has reached `UNREAD`. The loop then ends as it ends on a
handle's fault, by the lines that stand: it writes `unhealthy` with the reason `stores`, posts the health document
and answers 1, at the eighth step itself and ahead of any further wait. The loop so takes the road that
`306-a-dead-spool-handle-ends-the-host-as-a-store-s-fault-does.md` gave a dead spool handle and a store's fault:
`unhealthy` with `stores`, status 1, and one restart by the unit. The constant and the new function are private to
`run.rs`. The count is one atomic field, so the value stays shareable.

**What counts, and the line.** One thing counts: a step that answers `Stepped::Unread`. Every other answer of a step
sets the count to nothing: a pass of any kind, an idle one among them, and a step under a pause. A handle's fault is
read first, so a store that names a fault ends the loop at once with the fault's own line. `Faults::named`, which
names the first fault for the entry's line, names the count behind the four handles:

    tod serve: stores: <data>/records: the store's scope did not read at 8 steps in a row

The entry prints it as it prints a handle's fault. The text holds no error of the read: the step's answer carries
none, and `Stepped` keeps its variants.

**Why eight.** The figure is a working figure. A step that answers `Unread` reads idle, so the loop waits for a wake
or for its idle period of 5,000 ms before the next step. With no arrival, eight such steps span seven waits: a
service whose read of the store's own scope row fails at each step keeps its settled state, `healthy` behind a
wired gate, for seven idle periods, 35 s, and the time of its eight steps, counted from the first failed step, and
then reads `unhealthy`. The time of the steps is no fixed figure: a call of the record store that meets a held lock
answers behind the store's busy timeout of 5 s. The service's own intake endpoint wakes the loop behind each append,
so under arrivals the count is reached sooner: it is a count of steps and no span of time. Reaching it costs one
restart of the unit: the listener is closed for the unit's restart delay, 5 seconds by H3 of the specification, and
for the start. H3 stands in the body of #209. A count of one would close the listener for that delay at each passing
error and would hide behind a restart a store that answers again. A greater count keeps a monitor that reads the
health file on the settled state for longer: a count of fourteen spans thirteen waits, 65 s.

**Reasons.** The count stands in the faults, and not in `Stepper::step`, because `tod load concurrent` steps the
worker through `Stepper::step` with a bound of its own of 64 steps, which a landed case meets over a row that stays
unread. The loop answers a status alone and its stepper is spent when it returns, so a count in the loop's frame
could reach the entry's line only through a new return type of `run::run` or through a print inside the loop, which
the wiring and the entry keep to themselves. The step's answer alone counts, as a count of steps: the alerts'
raising and the health document's figures are reads that the document already shows as `unreadable`, and the
cursor's reads reach the loop as an idle step. A span of time was set aside: the store's clock is a read of the
store that fails, the loop holds no other clock, and a case could not move one without a sleep.

**Limits.**

- A turn that the kernel refused for a payload the blob store does not hold prints no line yet.
- The count sees a failed read of the store's own scope row alone: where a take-in's put fails at a read of a
  compartment's file, or the read of the cursor's row fails, the worker drops the error, the step reads idle, and the
  service stays `healthy` (the case
  `the_loop_idles_healthy_and_quiet_where_reads_of_the_compartments_file_fail_for_good` of
  `crates/tod-syncfault/tests/read_faults.rs` on the branch `tod/tod-1/outside/explore-store-sync-faults/bet-28` at
  `6d1a2806`, tests alone).
- A start does not judge the shape of the store's own scope row, so a root whose row stays out of shape starts,
  reads its settled state for seven idle periods and ends again; the unit's count of restarts tells it.
- `Stepper::step` reads the store's own scope row only while the worker seeks: behind a pass whose `did` is
  `PassKind::Claimed`, `PassKind::Started` or `PassKind::Relayed`, each step passes without that read until a pass
  reads `PassKind::Idle` or `PassKind::Ended`, and the count stays at nothing for each of those steps. A pass whose
  read of the store's clock fails answers `PassKind::Quiet` and keeps the phase, and the run's deadline is then not
  judged, so with no handle's fault the phase lasts until the clock reads again or the process restarts; through it
  the health file keeps its settled state and the health document reads `unreadable`.

**Narrowed and ended sentences.** This decision narrows or ends these sentences, each quoted with its file:

- `216-the-limits-of-the-service-and-its-loop.md`: "A read of the record store that fails with an engine error other
  than damage names no fault, so each seeking step answers `Unread`, the loop commits nothing and the file stays
  `healthy` until the read answers again or the process restarts." (narrowed: or until the eighth such step in a
  row, at which the loop ends `unhealthy` with `stores`).
  `217-the-service-s-entry-takes-the-listener-s-key-and-settles-on.md` quotes that sentence's last clause and has it
  read as written behind the wired gate; it is narrowed with it.
- `216-the-service-s-entry-is-library-code-of-the-package-tod.md`: "After an idle pass, a quiet pass, `Unread` or a
  paused take-in that stored nothing it waits; after every other outcome it steps again at once." (narrowed for the
  eighth `Unread` in a row, behind which the loop ends), and "otherwise the status of the loop, which returns 1
  where a store names a fault" (it also returns 1 at the count).
- `306-a-dead-spool-handle-ends-the-host-as-a-store-s-fault-does.md`: "The loop reads the handles' own state and
  judges no answer of a port." (narrowed: it counts one answer, the step's failed read of the store's scope row), and
  "A failed read of the record store that names no fault, #216's limit, unchanged." (ended for a read of the store's
  scope row that fails at eight steps in a row).
- `367-a-refused-start-and-a-loop-s-fault-print-one-line-that-names.md`: the row "a fault ends the loop" of its table
  of lines gains this decision's line, and its narrowing of the catalog's EP-14 for "the line of a refused start, the
  line of a loop's fault and the `Refusal` value that carries them" covers that line, which names its entry under
  the root.
- The catalog's SV-21, "After an idle pass, a quiet pass, `Unread`, or a paused take-in that stored nothing, the loop
  blocks until a wake or the idle period of 5,000 ms", by the same narrowing; SV-23's rule gains this end of the loop.
