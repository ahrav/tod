# A run belongs to the task of its accepted submit
Area: Ports

A run of `Runner` belongs to the task of the `submit` that the runner accepted under the run's id. Under an id
whose run belongs to another task than the call names, no call of `submit`, `poll`, `answer` or `stop` succeeds and
none changes the run: no peer starts, no request is handed over, no reply reaches a peer, and the run's next poll,
its outstanding request and its end stay as they were. A call that the runner judged returns an error of kind
`Refused`; a call lost ahead of that judgment may return `Unavailable` or `OutcomeUnknown`, as a submission does
that the in-memory runner's armed `SubmitDropped` drops. A repeat that names the run's task answers `Duplicate`.
The rule holds for a live run and for an ended one, within one adapter value, as the repeat rule does. No
reservation handle, token or record enters, and the correlation id keeps its width.

The ground: two port families built from one seed mint equal ids, so two workers that share a runner can meet on
one id for two tasks. Before this rule a worker that repeated a submit behind an unknown outcome took the other
task's run as its own: the repeat answered `Duplicate`, and the worker polled that run, answered its requests from
its own task's rows, and stopped it. The rule lands before any binary wires a worker to a runner that a second
submitter can share.

`poll`, `answer` and `stop` take the task behind the run's id; `submit` keeps its parameters:

```rust
fn poll(&self, run: CorrelationId, task: TaskId) -> Result<RunPoll, PortError>;
fn answer(&self, run: CorrelationId, task: TaskId, seq: u64, reply: RunReply) -> Result<(), PortError>;
fn stop(&self, run: CorrelationId, task: TaskId) -> Result<(), PortError>;
```

The sentences of `crates/tod-core/src/ports/runner.rs` above the suite that change, in the decision panel's words:

| Where | Before | Now |
|---|---|---|
| `Submitted`, last paragraph | "`Runner` narrows this for a run that its caller polls, which reports its end through `Runner::poll`." | The sentence stays, and one follows it: "`Runner` also narrows the repeat rule by the task: under an id whose accepted work belongs to another task than the call's, `Runner::submit` returns `Refused`." |
| `Runner`, first paragraph | "`submit` accepts the work and starts one peer; `poll`, `answer` and `stop` act on a run that `submit` accepted, and under any other id each returns an error of kind `Refused` and changes nothing." | "`submit` accepts the work and starts one peer, and the run belongs to the task of that call. `poll`, `answer` and `stop` act on a run that `submit` accepted for the task they name; under an id with no accepted run each returns an error of kind `Refused` and changes nothing. Under an id whose run belongs to another task than the call's, no call of `submit`, `poll`, `answer` or `stop` succeeds and none changes the run: its next poll, its outstanding request and its end stay as they were, and a call that the runner judged returns an error of kind `Refused`." |
| `Runner::stop` | "If `run` holds accepted work when `stop` is called, every later successful poll of `run` returns `Idle` or `Ended`, whatever that `stop` call returns." | "If `run` holds accepted work of `task` when `stop` is called, every later successful poll of `run` returns `Idle` or `Ended`, whatever that `stop` call returns." |
| `RunEvent` | "Each `stop` call under an accepted id logs one `Stopped`; a refused `stop` returns ahead of the log." | "Each `stop` call under an accepted id for the run's task logs one `Stopped`; a refused `stop` returns ahead of the log." |

Every other sentence of `Submitted` stays, the one on a retry after `OutcomeUnknown` among them: a successful retry
for the run's task answers `New` or `Duplicate`. The doc of `Runner::submit` keeps its text.

Both adapters keep the task beside each accepted id and judge it before they touch the run. The in-memory runner's
record of a run holds its task, and one private function, `run_of`, finds a run by its id and its task for `poll`,
`answer`, `stop` and a `submit` under an accepted id. An armed `SubmitDropped` is used up by a submission under any
id, ahead of that judgment; an armed `Answer` stands behind it, so a refused answer for another task leaves it
armed. A refused call logs nothing. The controls `on_submit`, `fail_next`, `runs` and `log` keep their signatures
and take no task: `runs` and `log` name a run by its id alone, and `on_submit` and `fail_next` act on the
adapter's next submissions and calls under any id. The child-process runner's map of runs holds the task beside
each run, and its private lookup takes the task: a `submit` for another task starts no child, and a refused
`poll`, `answer` or `stop` reaches no pipe and no process. The frame, the child's environment and the end sequence
stay as they were. Both adapters answer the refusal with one fixed detail, "no run of this task under this id",
for an id with no run and for an id whose run is another task's; no check reads the detail.

An error of kind `Refused` carries the refusal, and `Submitted` gains no variant: the three submit ports share it,
and no caller needs to tell the refusal for another task from any other refusal.

The submit suite, `conformance(runner, tasks, run)`, keeps its parameters, and the helper `submits_once`, which the
three submit ports share, keeps every line. Each first submission names the first task, and a repeat that names it
answers `Duplicate`. For a repeat that names the second task the runner's suite function asserts `Refused`, with
the message "a repeat under one correlation id for another task than the run's", and hands the helper the answer
of a repeat for the first task in its place, so every id of the helper answers `Duplicate` to the first task
behind each refusal: a runner that frees an id, or gives it to the other task, once it refuses a call fails. The
sandbox's and the model access port's suites, which share the helper, do not change.

The poll suite takes two tasks where it took one: `conformance_polls(port, arm, pace, idle_bound, tasks, run)`, its
first parameter renamed from `runner`. It submits and drives its four standing runs for the first task. Steps 1 to
6 keep every assertion and its message and keep their text but for one `.clone()` that step 7 needs: the suite
calls the runner through a private value, `AsTask`, that names the first task in `poll`, `answer` and `stop`, and
its wait helper takes that value. Step 7 stands last, on a fifth run: an `Echo { asks: 2 }` run of the first task
under the draw `0x4008`. While request 1 is outstanding, while request 2 is outstanding and after the run ends as
`Exited`, the suite calls `submit`, `poll`, `answer` and `stop` for the second task, in that order. The `answer`
names the outstanding number, 1, then 2, then 2 behind the end, and carries the reply id of the draw `0x4005`,
which no accepted answer of this run carries. Each call returns `Refused` ("`<call>` for another task than the
run's"), and behind each the run's poll for the first task returns what it returned before ("a refused `<call>`
for another task leaves the run's poll as it was"). Request 2 carries the digest of answer 1's id alone, so the
refused answer reached no peer; answer 2 repeats answer 1's id, as `Echo` needs for its exit; and a repeated
`submit` of the first task then answers `Duplicate`. While request 2 is outstanding, an `answer` for the second
task under the answered number 1 is `Refused` too, so an adapter that answers a repeat of an answered number ahead
of the task fails. The suite now arms five submissions. Step 7 stands on a run of
its own, since calls for another task inside steps 3 and 4 would move three standing controls of the suite to
another rule than the one they pin. Both adapters run both suite functions with two tasks:
`conformance::runner::in_memory` in the core and `conformance::runner::child_process` in the adapter crate. Each
runs one suite call with the tasks swapped on an adapter value that already holds runs of the other task, so runs
of both tasks stand side by side and each task's calls are refused on the other's runs.

This narrows these published sentences:

- #72, C2: "No existing signature changes but `Sandbox::submit` with its suite function." The three signatures of
  `Runner` and the poll suite's task parameter change too.
- #72, decision 2: "`Runner` keeps `submit` with #1's repeat rule", and the catalog's "the first submit of an id
  answers `New` and every later one `Duplicate`". For the runner every later submit answers `Duplicate` to the
  run's task and `Refused` to another.
- The rows of #76 and #83 that answer `Duplicate` whatever the task, and the sentence of
  `83-the-child-process-runner-s-threads-and-its-end-sequence.md`: "A recorded id answers `Duplicate`, whether its
  child lives or its run ended, and starts nothing." A recorded id answers `Duplicate` to its run's task and
  `Refused` to another, and starts nothing.
- The sentence of `76-the-poll-suite-checks-its-last-reply-and-answers-one-run-bes.md` and of
  `76-the-poll-suite-keeps-two-live-runs-side-by-side.md`: "The suite keeps its parameters, its four armed
  submissions in their order and every assertion the ticket lists". The suite takes `tasks` in place of `task`
  and arms a fifth submission behind the four, which keep their order and their assertions.
- `76-the-runner-polls-answers-and-stops-a-run-with-a-scripted-pee.md`, for the trait's rules, which now hold for
  the run's task, and the poll suite's parameters.

What waits, each with what brings it forward. A reservation handle apart from the task, for two submitters of one
task that must not adopt each other's run: until then two workers of one task that meet on one id are not told
apart, so the second's first submit is answered `Duplicate` and ends its wake, and its repeat behind an unknown
submit adopts the run; evidence would be a design in which two hosts run workers for one task at once outside a
takeover. An authenticated submitter, which comes with the first runner that a process outside the host can
reach, under the security policy's listener rules: until then the task a caller names is the caller's word, and
the rule keeps honest workers of two tasks apart and is no boundary against a caller that names another task. The
runner tells tasks apart by their `TaskId` alone, so two stores that mint one `TaskId` share its runs. A wider
correlation id, which no evidence asks for. Committed controls for step 7's refusals and for the submit suite's
refusal, wrong runners among the unit cases of `ports/runner.rs` that each fail the suite at one message: the pull
request shows them as scratch runs, and a read of a judged file that finds an assertion of step 7 weakened or
dropped, or a third adapter of the port, brings them forward. An overlap of first submits for two tasks on one
fresh id in the submit suite, which the review of the pull request found missing: it strengthens the published
suite for every adapter, and the runner's next cycle takes it with both adapters. Calls for another task as steps
of the poll suite in three more places: on a live run with no request, on a run that ended as `Stopped`, and for
a task whose id differs from the run's in its time alone. The probe of the pull request planted defects there
that passed both suite functions; each adapter's own cases now fail them, and the suite form needs a sixth armed
run, so the runner's next cycle or a third adapter of the port brings it forward.
