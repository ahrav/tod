# The launch hook, the error stream's setting and the triage arm of the peer
Area: Sessions

Ticket 551. These are the other choices of the launch of a triage session. What a session is handed and the agent's
directories have a file each.

## The launch hook

`ChildRunner::on_submit` takes a function from a task to a launch. It is a method of the runner's type and no item of a
port. `submit` calls the function behind its check of the id, under the lock that it holds from that check to the record
of the run. So one free id runs the function once, and a repeated submit runs nothing.

- *A function that fails accepts nothing.* Its error is the error of `submit`, and the id stays free. The service's
  function answers `Unavailable`, and the worker ends the wake as not started.
- *The order inside `submit`:* the window's join, the check of the id, the reaper thread's start, the function, the
  child's start. A reaper thread that does not start costs no launch.
- *`new` and `set_launch` keep their forms.* Each gives one launch for every task. The last call of `set_launch` or
  `on_submit` decides.
- *The time.* The function runs in the worker's pass. The service's launch walks no tree and makes a fixed count of
  calls on the file system. Its reads of the store have one part that grows: read (d) of issue 523 scans the event rows
  for a task with a completed wait.

**The function of the service** is `Launcher::launch` in `crates/tod/src/serve/launch.rs`. The construction site hands
it to the hook in the place of the launch that started no program. `Host::on_launch` receives each launch that it
returns. The program is `/proc/self/exe`, so `tod peer` starts from the running service's own image, also where the file
was replaced since. The path is a constant and no name of the environment.

## The error stream's setting

`Launch::host_errors` gives the child the host's standard error. A launch without it gives the null device, as before.
The service's launch sets it, so the peer's fixed lines reach the service's error stream. The peer starts the unit's
client, and the link starts the program, each with the null device, so no byte of a link, of a client or of a program
reaches it. A failure of the peer's own process writes there what the language's runtime writes.

## The words of the peer

| Word | Value | Count |
|---|---|---|
| `--inputs` | the path of the inputs file, whose last part is the task's id | at most one, and only beside the unit's settings |

It stands among the options `--wrap`, `--hide`, `--cover` and `--show`, in any order, directly behind the two
directories. The peer takes it out, and the link gets no word of it. A path whose last part is no task id reads the
usage text. The word turns the triage arm on. A line without it runs the plain course as before.

The service's launch writes the unit's settings, `--inputs`, and the policy's output limit as the two words
`--output-limit` and the number. The spelling as one word would read as a pair of the program's environment and would
turn the link's shaping off with no message, so a case reads the limit back from the link's own parser. No word names a
model, since the link removes that member. The one pair of the peer's environment is
`XDG_RUNTIME_DIR=/run/user/<id>`, where `<id>` is what `stores::run_user` reads, as the peer spells it for the unit's
client. The grace is the runner's default of 2 seconds.

## The triage arm and the inputs file

The three host reads are made in the service, and the course runs in the peer, which holds no store handle. The launch
writes the reads as `var/tod/agent/inputs/<task>`, mode 0600, by an exclusive create behind the removal of an earlier
one. The form is JSON of three parts: the typed delivery, the stored judgment and the replay's outcome. It is private to
one build and holds no version, since the peer starts from the service's own image.

`Snapshot::read` reads the file once, ahead of the loop, and at most `INPUTS_MAX`, 164,368 bytes: the typed bundle's
bounds and those of the two later reads. The largest value that the reads can give stands inside it. A file that is
absent, longer or out of its form ends the run ahead of the loop with no request and the word `host`. No wake context
was read by then, so the line takes the task's id from the file's name. The loop then runs with the course `Triage` for
the private sink.

## The word `cut`

A session that the call cap of issue 523 ends leaves the line with the word `cut`. `Cause::Cut` is the one word that
`546-a-session-with-no-result-leaves-one-line-with-its-task-and-o.md` left to this ticket, and with it the closed set of
that file is whole.

**Limit: four ways out leave no line.** A triage run can end with no step and no line where the course exits at the wake
context, where the report that it read stands in another state than `Confirmed`, where the effect that it asked stands
in another state than `Confirmed`, and at a second `Session` move. The first two come ahead of any session. The third
can stand behind a session. `522-the-peer-s-loop-takes-a-course-and-the-triage-course-is-a-ma.md` says of the first
three: "The ticket of the triage launch gives the three their word in the closed set of causes, beside the first caller
that shows the line." This ticket gives them none. Its scope names the word `cut` alone, and landed cases of
`peer/mod.rs` hold the ending with no line for the second and the third. Such a task is read from its operation's row
and from the `restarts` alert.

**Limit: a `Stepped` reply is paired with any request.** `Shell::settle` ends a run as stepped where that reply answers
a request that was no step and the course exits. The kernel sends it for a step alone. This ticket changes no line of
that function, and the pairing with its case is a row for a later ticket.

## What a store of a configured service can hold

A configured service starts sessions that call a provider, so a store that it wrote can hold a hold of a call: a run
that dies inside a call leaves one, until a later run's start clears it by
`528-a-run-s-start-clears-the-holds-that-dead-runs-left.md`.

## The sentences this ends or narrows

The landed files keep their bytes.

- `83-the-child-process-runner-s-threads-and-its-end-sequence.md`: "A start clears the inherited environment, gives the
  child the launch's program, arguments and pairs, its standard input and output as two pipes and its standard error as
  the null device". The last clause holds for a launch without `host_errors`.
- `513-a-session-is-launched-by-its-task-into-two-directories-made.md`: "**One caller, a case.** A case hands the launch
  to the runner with the landed `ChildRunner::set_launch`, ahead of the pass that submits the run. No command of the
  binary calls `launch`." The word `serve` of a configured service now does, through the triage launch.
- `546-a-session-with-no-result-leaves-one-line-with-its-task-and-o.md`: "Under the child-process runner the peer's
  error stream is the null device, so a case is the one reader today." The service's error stream is the reader.
- `522-the-peer-s-loop-takes-a-course-and-the-triage-course-is-a-ma.md`: "As of this ticket no shipped path runs the
  triage course." The peer of a configured service runs it. The sentence on the three ways out is quoted above.
- `523-a-session-makes-at-most-32-provider-calls-and-can-ask-a-repl.md`: "With this ticket five ways out end so: those
  three, the cut and a second `Session` move." The cut now ends as `Ended::NoResult` with the word `cut`.
- `545-a-session-of-a-real-program-runs-in-one-unit-behind-four-con.md`: "A line of `tod peer` holds at least one
  `--wrap`, one `--hide` and one `--cover`, or none of the four options; every other line reads its usage text". A line
  with the four can also hold `--inputs`.
- `545-the-unit-s-network-namespace-authenticates-the-caller-of-the.md`: "At this head the shipped path runs the plain
  course, whose cap is none, and test code alone makes the triage course, so no shipped run joins a unit with a cap
  yet." A session of a configured service runs in a unit under the cap of 32 calls.
- `550-the-agent-s-names-the-construction-site-and-its-working-figu.md`: "The first three values are judged and dropped
  here." The launch uses them. And: "The site hands an empty goal until the launch's ticket hands the goal file in, and
  no call is made under that version." The site hands the goal file's bytes in.
- `550-a-service-configured-for-the-agent-holds-two-sources-and-ano.md`: "The construction site hands the runner a
  launch that `tod-runner-child` refuses ahead of any process. So a configured service starts no session and makes no
  provider call." It starts one session a task of `triage`.
- `528-the-spend-record-rises-to-form-level-3-for-a-hold-s-call.md`: "A store with no provider wired holds no hold: the
  peer that `tod serve` wires asks for no model call and no provider call, and `reserve_spend` has no caller outside the
  tests." It stands for a service that is not configured for the agent.

## The cases that change

None stands under a judged prefix. The first is landed, and the file on what a session is handed names it. The others
are of the drafts of issues 523 and 550, and each line changes because this ticket's scope names what it holds.

| Case | Change |
|---|---|
| `no_source_file_names_the_module_of_the_launch_by_a_path` | the list gains two files |
| `a_cut_reaches_the_course_behind_the_wait_for_the_child`, `a_session_of_33_calls_is_cut_behind_answer_32_and_plain_relays_every_call`, `a_cap_counts_the_calls_behind_the_names_alone_and_cuts_no_session_ahead_of_their_compare` | a cut session ends with the word `cut` and no longer with no line |
| `the_names_give_the_values_that_the_site_takes_unchanged_and_none_of_them_configures_nothing` | `Agent` gains the program's words, its pairs and the wrapper's words |
| `a_configured_start_holds_the_child_runner_the_policy_and_the_adapter_and_another_none` | the version is of the goal file's bytes, and the submitted task has a row |
| `the_production_launch_starts_no_program_and_leaves_the_event_pending` | the production launch starts a program now. The case keeps its assertions over a launch of its own that starts none, and is named `a_launch_that_starts_no_program_leaves_the_event_pending_under_a_paced_alert` |
| the helper `made` of `tests/start/calls.rs` | the construction site takes the function of the hook |

`the_word_peer_takes_the_words_of_link_and_keeps_them_as_given` keeps its lines: the triage arm is a line of its own,
and a line without the word reads as before.

**What was weighed.** The task's id could stand in the inputs file, and the peer could then refuse a file of another
task. The course already compares the delivery's event and finding with the wake context, so a foreign file ends the run
there. The inputs could travel as words of the peer, but every local user can read a process's words.
