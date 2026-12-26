# Host code reads the task's one delivery, and a session is handed the prompt alone
Area: Triage

Decisions B17 and B22 of the specification in issue 517. No run request serves a payload's bytes, so host code reads the
task's delivery through the record store and the blob store ahead of the run. `delivered` in
`crates/tod/src/triage/inputs.rs` is that read, and it commits nothing. The specification names it read (a).

1. It reads the task's row and the index of the task's pending events.
2. It judges the event's row with `owns`: the row names the task and stands in the task's compartment.
3. It reads the blob under the task's compartment, never under the row's, at `ENVELOPE_MAX` bytes. That bound equals the
   listener gate's bound for an intake body, and a case holds the two equal.
4. It types the bytes with `decode`.

It gives none where the task has no row, where it has no pending event or more than one, where `owns` does not hold, and
where the blob is absent or passes the bound. It also gives none for a bundle
whose finding is not the one the task serves, for an empty delivery of a task that does not serve the goal, and for a
held body. A failed read of a store is an error of the launch. The specification names the cases that give none and is
silent on a store that fails: an error keeps the cause for the caller, and the run costs one grant either way.

`Inputs` is an alias of `Option<Delivered>`, where `None` is a delivery that the course cannot use. The next ticket joins
two more reads to it, and the two signatures that take it then keep their lines.

**One shared check.** `owns` stands ahead of every blob access. The two later host reads of the specification, of a
stored judgment's payload and of a replay's result, call the same function.

**Rule G.** The inputs are a snapshot from before the run and are not refreshed inside it. The course uses them only where
the wake context's pending events are exactly the one event that the inputs typed. A wake with no operation of the task
and no such agreement ends with no step, and the next launch reads again. A finish behind a judgment of the same run
lists that one event. Row W2, the finish of a run that finds its judgment `Confirmed`, reads no inputs and lists every
pending event of the context. The route gives each arrival a task of its own, so both name one event.

**The ruling on a task's facts (OQ-B3), 25 December 2026,**
`ask:c96-a-task-s-facts-and-the-host-reads-of-the-triage-course`. A task's facts do not follow the rows it writes in this
increment, and the three host reads are admitted under the shared check, the task's own compartment and the stated bounds.
The question returns whole at each of these events:

- the first ticket by which a shipped code path starts a triage session, or by which a session is a real program or is
  served by a real provider, whatever that session is handed;
- the first grant of an outward destination;
- the first scope with a second compartment or a second destination;
- the held findings handed to a session;
- the first file that hands a host read to a session.

**The limit of that ruling's ground.** Two of its items are properties of the course and the loop on the peer's side of
the run's pipe: a session's output names one act and at most one text, and no output of a session chooses a host read.
They hold for a session whose only words to the host are the link's frames. A program that could write on the run's pipe
would be bound by neither.

**A session is handed the prompt alone.** `launch` in `crates/tod/src/triage/session.rs` makes the read, calls
`session::launch` with the bytes of `crates/tod/goal/triage.md` as the prompt, and returns the peer's words with the
inputs for the course. The session directory holds `prompt.md` and no other file that host code wrote. No byte of a host
read reaches a session.

**The goal file's content rule.** The file is compiled in and its bytes are fixed: no value is formatted into it. It holds
instructions alone and no fact of a delivery. It names each act that `check` admits at the same commit and no other act.
It names no host, account, model, person or address, holds no absolute path and no credential, and names the result file
by its relative name. A review holds this rule.

**The published sentences beside this decision.** The landed files keep their bytes.

- #509: "`session::launch` has no caller in `crates/tod/src`, and `tod peer` and `tod link` each refuse without the test
  variable (R20)." The first half is narrowed: the triage launch is the one caller in the library, no command of the
  binary and no arm of `main` calls either launch, and the triage launch has no caller under `crates/tod/src`. The second
  half stands.
- `513-a-session-is-launched-by-its-task-into-two-directories-made.md`: "**One caller, a case.** A case hands the launch to
  the runner with the landed `ChildRunner::set_launch`, ahead of the pass that submits the run. No command of the binary
  calls `launch`." The last sentence stands. The triage launch is a second caller, and its own callers are cases.
- One case of #513 changes with that sentence, by a ruling for this ticket:
  `no_source_file_names_the_module_of_the_launch_by_a_path` in `crates/tod/tests/session.rs`. It lists the source files
  that name the module `session` by a path. It expected none, and now expects `src/triage/session.rs` alone, so a second
  such file still fails it. Its name is the one of #513. It counts files and no calls. No other line of #513's cases
  changes.
- #509's companion says of this increment that it "binds the prompt to the events the step handles." The prompt holds no
  byte of an event. Rule G ties the inputs to the one event that the finish lists.
