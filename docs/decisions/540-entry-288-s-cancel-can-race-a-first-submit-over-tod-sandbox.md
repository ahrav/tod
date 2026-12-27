# Entry 288's cancel can race a first submit over tod-sandbox-unit
Area: Ports

This entry narrows one sentence of `288-a-stored-tool-call-whose-job-is-gone-is-served-again.md` over
`UnitDirectory` of `tod-sandbox-unit`, an adapter that starts no program:

"So a cancel cannot race a first submit that a stalled earlier holder still has under way: that submit names the
lost instance and is refused."

The adapter also ends what another sentence of that entry says of the workspace:

"A task can park while the sandbox holds no job for its call: the workspace ships the compute and sandbox ports in
memory alone, so a host restart loses each job and each instance, and a first submit answered with an unknown
outcome that accepted nothing leaves the same state with no restart."

The workspace now ships the two ports over a directory as well, and a process that opens that directory again reads
each job and each instance. The service of the package `tod` still wires the in-memory adapters, so there a restart
loses both. The rest of the sentence stands.

Every other sentence of that entry stands. The code is cited as it reads at `9094d492`; the measured row keeps its
own revision, `4a701fc1`.

**The narrowing.** `submit` in `crates/tod-sandbox-unit/src/lib.rs` reads the instance, then the accepted ids, and
then puts the job in place, in steps and under no lock. Where the instance ends behind the first read, the submit
can still answer `New` and leave its job on an ended instance, and the cancel of the call's wait can commit ahead
of that put. Two overlapping submits of one id around that end can answer `New` and `Refused`, which the in-memory
adapter's lock excludes.

Such a job starts nothing, since the adapter starts no program. `holds` in `crates/tod-sandbox-unit/src/store.rs`
judges a job by the `ended` mark of its instance, so `probe` answers `Gone` for it and `log` answers `Refused`. The
next pass of `sweep` gives it the one result `not started: no command`. The kernel settles a wait at most once:
`settle_under` in `crates/tod-kernel/src/tasks/mod.rs` commits a completion offered to a settled wait in the event
alone, so this result changes no cancelled wait.

**Why the window is narrow as built.** Three readings of the code bound it:

- The adapter ends an instance in two places: a pass whose handed time has reached the instance's `until`
  (`crates/tod-sandbox-unit/src/sweep.rs`), and `release` (`crates/tod-sandbox-unit/src/lib.rs`).
- `run_tool` in `crates/tod-kernel/src/tools/mod.rs` opens a tool call's wait with the instance's `until` as its
  deadline.
- No line under `crates/tod-kernel/src/` or `crates/tod/src/` calls `Compute::release`. Its callers are the port's
  suite and test code.

So the sentence is given up only for a first submit that straddles its own wait's deadline, as the time handed to
`sweep` reads it. No crate calls `sweep` yet; by
`540-one-directory-answers-the-sandbox-and-compute-ports-and-clos.md` its caller hands it the clock that times the
wait. An operator who writes an `ended` file by hand, the repair which that file names for a record that does not
read, ends an instance outside this reading. The port guarantees none of it: `Compute::release` ends an instance
for any caller at any time.

**What ends the narrowing.** Each of these brings the form back to the decision panel:

1. An adapter of these ports that starts a program. A job accepted behind its instance's end would then run, so the
   first such form of `tod-sandbox-unit` takes one lock in `submit`, in `release` and in the pass's end of an
   instance.
2. The first caller of `Compute::release` in the kernel or the service.
3. A change of what `submit` reads ahead of its put.
4. A measured row of the interleaving that reads otherwise than `New` on the submit, one result at the next pass,
   `Gone` on `probe` and `Refused` on `log`.

**The measured row.** The interleaving was measured on 26 December 2026, with this result.

A copy of the adapter with one added stop in `submit` between the read of the instance and the put; one run, by a session that built none of the ticket, on the draft's head `4a701fc1`.

| Call, in order | Answer |
|---|---|
| second `release(instance)` inside the first's `submit` | `Ok(())`; `held` is empty |
| first `submit(instance, id, v1)` | `Ok(New)`; `jobs/<id>/job` stands |
| `probe(Job(id))`, `log(id, 0, 1)` | `Gone`, `Refused`: ahead of the pass, behind it and behind `sent` |
| `submit(instance, id, v1)` again | `Ok(Duplicate)` |
| the next pass, and one more ahead of `sent` | one arrival each time: key the id's 32 digits, kind `tool-result`, payload `not started: no command`, correlation id the job's |
| `sent(id)`, then a pass | `Ok(())`, no arrival |
| `submit(instance, fresh id, v1)` with no stall | `Refused` |

The caller holds `New` for a job that every probe reads as `Gone`, and one result for it arrives at the next pass.

This row meets the decision panel's condition for the form as built.
