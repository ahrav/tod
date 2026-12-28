# The runner's word ends the loop's wait and the loop hands over each closed replay
Area: Service

Ticket 552. Behind issue 551 a configured service ran triage sessions, and two gaps stood. Each turn of a held run
waited out one idle period of the loop where the intake was quiet. And the ports for the sandbox and compute were the
in-memory stand-ins, so nothing closed a session's replay and its wait ended at its deadline. This change closes both.

**The decision panel's reading.** On 27 December 2026 it read the form as built at `b0c74fda`: the ready hook as the
runner's method, with the host's wake as first caller; the adapter in both ports of a configured service; its pass at
the head of each loop pass; what a failed pass, append or mark does; and the refused park behind a tool call, unchanged
but here first reached on a service. One seat admitted it as built, the other with the one change of `aae1e459b`: a line
for each streak of failed passes. A change of the acts that give the runner's word, the pass's place, those three
failures, the adapter's ports or a line of the triage course returns to it; a round's fix under the form, with its case,
does not. It ran no unit, placed program, provider's call or case; the first review round and the probe came later. By
its rulings on the session's unit, no real program's session starts on a deployment ahead of its host-run lines. The
commit `69272d11e`, by which `on_ready` drops a replaced ready function with the lock of the starts free, is the second
review's fix under the form read, with its case, and did not return to the panel.

## The runner's word

`ChildRunner::on_ready` takes a function. It is the second hook that issue #509 states, and an inherent method of the
runner, so no file of a port changes. The threads of the runner call it behind five acts, each of which can change what
`poll` answers for a run:

| Act | Thread |
|---|---|
| a request is parked and every reply before it is written | the reader |
| a reply is written and a request already stands parked | the writer |
| the child's output ends, or a request does not read | the reader |
| a reply does not reach the child | the writer |
| the child of an earlier end is collected, or its state reads as stopped | the reaper |

- One request gives one word: the reader and the writer judge the same two facts under the run's lock, and the later of
  the two acts gives it. A reply with no request behind it gives none, so the loop still waits while a held run has
  nothing ready.
- The function runs with no lock of the run held, so it can call the runner.
- A run takes the function that stands at its `submit`. Where a request is ready or the run has ended by the time the
  function is set, `submit` calls it once itself, with neither its own lock nor the run's held, so no act goes without a
  word.
- The function runs on the runner's threads or, by the item above, on the thread that calls `submit`, which on a
  service is the loop's. It must return at once: one that blocks or panics stops the thread that called it. It can run
  behind the runner's drop. The host's wake is a send that never waits.
- An act of a port call gives no word, since its caller holds the answer.

`Agent::made` keeps the runner's type inside `serve/agent.rs`: `Made::on_ready` takes the host's `Wake`, the one that
the intake's handler calls. `serve::served` calls it once, ahead of the loop. `serve/run.rs` and `serve/wire.rs` name
no item of the runner, and the landed case on that list keeps its lines.

The wait holds at most one word. A request that the loop finds by itself leaves its word standing, so the next wait
returns at once and the loop makes one quiet pass more. The one step site and the idle period stay as they were.

## The adapter in the two ports

A configured start puts one `Arc` of `UnitDirectory` into `sandbox` and `compute`, over `var/tod/data/sandbox`. It
makes the directory with mode 0700 where it is absent, and refuses one of another owner or with a bit of the group or of
others. That stands behind the comparison of the stored cap, so a refused root is left as it was. A directory that does
not open ends the start `unhealthy` with `stores` and one line that names it. An unconfigured start makes no such
directory and keeps the stand-ins.

The value travels in `Made`, so no listing of `Wired` changes and no landed case does.

**No `create` apart from `open`.** `540-one-directory-answers-the-sandbox-and-compute-ports-and-clos.md` leaves that
to this ticket. A start cannot tell a root that lost the directory from a root that an earlier build of a configured
service made without it. Both get a new one. A lost directory frees its ids and numbers, and the kernel reads an open
call whose instance is absent as gone.

## The pass in the loop

At the head of each pass of the loop, on its one thread and under the root's lock, `serve::run::hand_over` calls
`sweep` with the record store's time, appends each returned arrival under `triage` through the producer's handle, and
calls `sent` behind an append that answered its position. Then the loop steps the worker, whatever that step reads: a
paused store's results are appended too. The stop point `Stop::Appended` stands between the append and `sent`, as it
stands between the handler's append and its answer. The append shows on the row of `triage` in the health document as
the handler's does, under the same guard. It calls no wake, since the step follows in the same pass.

| What fails | What follows |
|---|---|
| the record store's time does not read | no pass of the adapter; the loop goes on, and a fault that the store latched ends it behind the step |
| `sweep` | no arrival; the loop goes on, and the next pass tries again. The first failed pass of a streak prints one line, as the limits below say |
| an append | the result stays unsent and is handed over at the next pass. The row of `triage` shows the kind until a later append of that source lands. Where the error closed the producer's handle, the loop ends behind the step by the landed rule, and the next start hands the result over |
| an append of unknown outcome | such an answer closes the producer's handle, so the same follows. Where the append had landed, the intake drops the repeat |
| `sent` behind a landed append | the loop ends as it does on a fault of a store: status 1, `unhealthy` with `stores`, and one line that names the directory. The step of that pass is not made. The next start appends the result once more, and the intake drops the repeat |
| the process, between the append and `sent` | the same repeat at the next start |

A failed `sent` ends the loop because a loop that went on would append one arrival at every pass.

**The function that empties `scratch/` waits.** The companion of issue #533 says, in section 2.2: "What a kill leaves
in `scratch/` is emptied by one function of the crate, which the service's start calls under the root's lock ahead of
the first call of a value; a value's own open removes no name, and no call reads the directory." No such function is
built. A name left in `scratch/` is inert to every call, so no criterion and no case of that specification observes
the function. What brings it back is a host run that reads names standing in `scratch/` behind a count of stops, or
the first program that writes under it.

## Limits

- **An empty record stops every replay (L21, wider).** The adapter syncs nothing, and no later step of a tool call
  syncs an instance's `record`. A process kill leaves no empty one. A host loss that discards unsynced writes can,
  as long as the host has not written the record's bytes to the disk. `held` then fails for every owner and each pass
  of the adapter fails, so no result is handed over. A tool call answers `Unavailable` ahead of its wait's commit: no
  wait is stored, the run ends with no step, and the restart bound grants the task again. Each such grant runs a
  session and pays its calls. Behind eight of them the `restarts` alert names the task, and it is granted again behind
  each rest, which grows from 300 s to 9,600 s, inside the scope's cap. The line of the first failed pass tells it and
  names the instance. The service reads `healthy` meanwhile. It ends
  when a hand writes the file `ended` beside that record. The chaos stage of the deployment's ticket reads it, with a
  host lost at several delays behind a `provision`.
- **No start reads the file system of the adapter's directory.**
  `540-one-directory-answers-the-sandbox-and-compute-ports-and-clos.md` asks its caller for "a root whose three parts
  stand on one local file system that holds hard links, and `open` does not check it". This start is that caller. It
  asks for XFS on `var/tod/data` and its `records/`, `blobs/` and `spool/`, and not on `sandbox/`. The deployment
  therefore mounts nothing at `instances/`, `jobs/` or `scratch/` under it. Under such a mount the start succeeds, and
  each `rename` or hard link that crosses it fails, as a tool call that answers `Unavailable` or a failed pass.
- **The pass grows with every replay ever made (L21).** No name of an instance or a job is removed, and each pass of
  the loop lists all of them. On one aarch64 host with a warm cache a pass over 100 ended instances with their sent
  jobs took 0.93 ms, over 1,000 10.9 ms and over 5,000 55.4 ms, the median of 21 each. A cold cache was not read. A
  triage task makes at most one replay. The service shows no time of the pass, and a host reads the count of names
  under `var/tod/data/sandbox/jobs`. The stress stage of the deployment's ticket reads the pass's time in the
  configured loop at several such counts, with the cache's state. That reading brings the question of a removal or an
  index back, whatever it says.
- **A failed pass leaves one line for each streak.** Where `sweep` fails and the pass before it answered, or no pass ran
  since the start, the loop prints `tod serve: stores: /r/var/tod/data/sandbox: <the error>` on the service's error
  stream and goes on. The error is the adapter's, its kind and its text. A further failed pass of the same streak prints
  nothing, also where its error is another one. A pass that answers ends the streak, and the next failed pass prints
  again. No row of the health document changes. The loop waits for the write as the worker does for the line of a failed
  launch: up to 5,000 ms on a full pipe, and with no bound on a regular file with no thread to write it. A stored wait
  times out. A call whose own read of the directory fails stores none, as the limit above says.
- **A result can arrive ahead of its own run's park.** `523-a-task-makes-one-tool-call-the-replay-of-its-bundle.md`
  states what follows, and the paragraph stands: "**A refused park ends the run with no step.** A worker's take-in can
  settle the wait between the tool call and the park, and the kernel refuses a park with no open wait. The course asks
  nothing further. Behind the lease's expiry a fresh launch reads the result. A second wake context in the same run
  would be judged on inputs that were read ahead of the run and hold no result. The cost is one grant with no step, at
  most once a task: up to one lease term, or the restart bound's rest where that grant reaches the bound." What this
  change adds is its reach. No code closed a job before, so on a service the state could not arise. Now the pass
  behind a tool call appends its result, and 1,000 ms of store time between the worker's last take-in and the park
  bring it about. The wait settles once, and the peer leaves its line with the word `host`. Two landed cases hold the
  course, `a_completion_taken_in_ahead_of_the_park_is_used_once` and `a_replay_is_one_tool_call_and_then_one_park`,
  and keep every byte. A cure would need a read of the wait, a request by which a run reads a completion, and a second
  session in one run or a judgment with none behind the replay. A measured count of such grants on a deployment brings
  it back, or the first job that starts for a tool call.
- **An instance whose end cannot be marked fails the pass.** Where the directory cannot be written, as an instance at
  mode 0500 for a user with no privilege, `sweep` answers `Unavailable` at each pass. That chaos stage reads it too.
- **`Compute::release` has no caller** in the kernel or the service. The first one brings the adapter's form back to the
  decision panel.
- **L8.** A `dst` delivery under the 32 digits of a job's id, posted ahead of that job's result, makes the intake drop
  the result. The wait then times out.
- **L15.** No bound on the kept waits of one take-in is built. A triage task parks one tool call and its result
  arrives at the next pass, so a page of 64 kept waits needs 64 tasks parked at once.
- An append of the loop waits for the producer's lock behind the listener's workers, as the loop's read of a dead handle
  does.

## The sentences this narrows

The landed files keep their bytes.

- `540-entry-288-s-cancel-can-race-a-first-submit-over-tod-sandbox.md`: "The service of the package `tod` still wires
  the in-memory adapters, so there a restart loses both." An unconfigured service does. A configured one keeps both.
- The same file: "No crate calls `sweep` yet; by `540-one-directory-answers-the-sandbox-and-compute-ports-and-clos.md`
  its caller hands it the clock that times the wait." The service's loop calls it, with that clock.
- `550-a-service-configured-for-the-agent-holds-two-sources-and-ano.md`: "The sandbox and compute keep their stand-ins."
  On a configured service both fields hold the adapter.
- `216-the-model-and-sandbox-adapters-of-72-move-to-the-triage-agen.md`: "The fields of `Ports` for them stay filled
  with the in-memory stand-ins until then." The sentence holds for an unconfigured service alone.
- `219-the-handlers-handles-are-fields-of-the-wired-value.md`: "a second handle of the spool under `var/tod/data/spool`,
  which the intake's handler appends through and which the listener's eight workers share". On a configured service the
  loop appends through it too.
- The same file: "The handlers' stop point between the append's return and the answer, `Stop::Appended`, enters as the
  entry's other stop points do, through the host's stop callback." The loop calls the same point behind its own append.
- `216-the-layout-under-var-tod-and-a-set-up-that-one-rename-comple.md`: "`var/tod/data/`, a directory of mode 0700 that
  holds `records/`, `blobs/`, `spool/` and `sink.jsonl`." A configured root also holds `sandbox/` there.
- `219-health-reports-producer-failures.md`: "The flag is an observation of this process's intake route alone." The
  loop's own append sets the kind of `triage` too.
- `367-a-refused-start-and-a-loop-s-fault-print-one-line-that-names.md`, the row "a fault ends the loop" of its table:
  the loop's failed mark adds `stores: /r/var/tod/data/sandbox: <the error>`, and a start's refusal of that directory
  names it in the same form.
- `216-the-working-figures-of-the-service.md`: "After a pass with nothing to do the loop waits this long or until a
  wake." A word of the child-process runner is such a wake.
- `523-a-task-makes-one-tool-call-the-replay-of-its-bundle.md`: "The sandbox port leaves both forms to its adapter, and
  no adapter writes a result line yet: these forms are what the first one meets." `UnitDirectory` is the first one: its
  pass writes `not started: no command` for a job with no result, and the loop appends that line. The adapter starts no
  command and writes no `exited <n>`, so the form that types still has no writer, and a replay that this pass closed is
  judged with no reproduction.
- Issue #509, KTD22: "This increment builds nothing of it, since its one reader here would be a case's drive". It is
  built here, and criterion A15 is read through the service's entry.
