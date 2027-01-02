# A read of a row that another task stored takes that task's two facts
Area: Tasks, ledger and gate

This entry answers OQ7 of the tasks, ledger and gate specification for the rows that name their task, and changes its
decision 13 in this one point. Its ground is rule 9 of the source, which the first limit quotes.

- **The rule.** A wait, an operation, a trace entry and a task row name their task. Where `Kernel::read` takes such a
  row of another task into its closure, the reader also owes the `exposed` and the `read_private` of that task. A task
  row holds them itself. For the three other kinds the pass loads the named task's row behind the record and notes its
  version, or its absence, with those of its other rows. That row is admitted as a row that is read: outside the read
  set it denies the read, and outside the reader's own compartment it sets `read_private`. Only a host's `record_trace`
  stores a row that names a task of another compartment, since it copies what its caller gives. An absent row answers
  `Denied(Read)` and a failed load `Unavailable`, each with no fact stored. The rule holds for the record asked for and
  for each row that a note's citations reach, so the note of a tool call or of a question, which cites its wait, carries
  the facts of the task that made the call. An event is untrusted whatever its `task`, a binding that adds no fact.
- **The order.** A task's fact is stored ahead of the private record it is served, and so ahead of each row it makes
  from that record. The pass reads the other task's facts behind the row, compares both versions, commits the facts that
  the reader lacks and then answers. A fact that the other task takes later belongs to rows that it stores later.
- **What a run is told of an operation.** A request for an effect finds an operation by its id. Where the stored one
  names another task in the run's compartment, the run is answered by the row that the gate serves it: its state once
  settled, and `WrongTask` in flight. A row in flight that names the run's own task by then is `Contended`, and the run
  gets `OutcomeUnknown`, since its request may have stored an intent; it is free to ask again. An intent of another task
  with no version left for a takeover is served ahead of that refusal, also in a step. An operation in another
  compartment answers `WrongTask` with no fact.
- **A finish that names an operation of another task** in its compartment is served that row by the step's own plan,
  behind the checks of its waits and events and ahead of its evidence, and a denied read refuses it. The plan runs again
  where a named row moved by the end of the judgment, so the finish passes on the row whose facts it took. Contention
  that ends a finish behind such a fact is `OutcomeUnknown` too. The host's `commit_step` takes no such read.
- **An intent that is taken over** sets no fact: `plan_effect` replaces the task, the scope and the payload together by
  those of the task that asks.

**What ends.** In `63-two-facts-on-a-task-record-what-it-took-in-and-read-and-read.md` the half sentence "a wait or an
operation one task stores is served to another task of its compartment with no fact" ends; its words on a child task and
on a taken-over intent stand. `81-a-task-s-facts-do-not-follow-the-rows-it-writes-in-package-5.md` loses its title's
rule, the bytes of its first condition, which now come with the facts, and its sentence that the wait and the note of
`run_tool` and `ask_person` carry no fact of their task. Its words on a request that names a correlation id and on the
host's `jobs` stand. The ruling on OQ-B3 in `522-host-code-reads-the-task-s-one-delivery-and-a-session-is-han.md` loses
the same rule and keeps its three host reads. `522-a-held-report-ends-its-finding-s-later-tasks-as-repeat.md` loses two
things. Where a changed chain denies the read of a confirmed report, a request for `new` is answered `Denied`, no longer
with that report. And `Denied` reads as "no report stands" only while the report's task stands too: with that task
absent, a confirmed report is denied and a session starts. A `repeat` needs a read admitted at that moment and a send
of its own that is admitted, which is held where the reader took both facts with the report. Row 1.8 of
`751-sharing-revocation-and-the-life-of-a-workspace-are-three-con.md`, on a closure in the reader's own compartment,
holds where no row of it names another task with `read_private` or of another compartment. The sentence "Every other
`Contended` maps to busy" of `82-a-busy-reply-keeps-the-same-effect-identity.md` ends for the two cases above.

**Limits.**
- A second task still observes three things with no fact. The first is what an answer tells of an id: `WrongTask` a wait
  of another task, `Denied(Read)` an absent row, `Unproven(Evidence)` at a finish an absent effect, and its own wake
  context, by a missing row, an intent that another task took over. The second is the spend row of its compartment: the
  sum, and each hold's amount, correlation id, time and, where it has one, run and call position. The third is the hash
  of an answer that a connector's note keeps, since that note cites its connection alone. Beside them stand the time of
  a budget alert, which a request over the cap dates; a step's refusal for its size, which tells how many of its effects
  need an intent; the `created_at` of an intent that was taken over, which is that of its first write; and the status of
  an event, which its bound task moves. For these this does not keep "a run that reads untrusted content gets either
  private data or an outbound channel", and a grant to publish waits for a ruling.
- The rest touches no promise. No verb makes a child task, a claim, a subject or a link, and the first one that does
  carries the facts of the task that made it. A task that reads a row of a held task is held from then on, also by a row
  stored ahead of the other's private read. Nothing releases a held send: a restored grant lifts a block and never a
  hold, by decision 14 of the specification.
