# A session makes at most 32 provider calls and can ask a replay
Area: Triage

Decisions B20, B21 and B23 of the specification in issue 517.

**The call cap.** The trait `Course` has a second method, `call_cap`, which names the course's cap on a session's provider
calls, or none. It has no default body, so a course that leaves it out does not compile. `Triage` names
`SESSION_CALLS_MAX`, 32, and `Plain` names none. A course that wraps `Triage` and names none lifts the cap, and no code
checks that. The loop's `Session`
holds the calls that are left, in memory, from the cap at each session's start. It counts each `ProviderCall` that it
sends, the one repeat behind `Busy` among them, and judges the count ahead of each send. At the cap the loop sends
nothing, writes nothing to the link, ends the child plainly and hands the course `Event::Cut`.

The course answers `Cut` with the exit and writes no word. A `quiet` there would be a missed failure by a host rule. The
run ends with no step, so the kernel's restart bound grants the task again, and each such grant can pay up to 32 calls
again.

Two edges follow. A first `Busy` of a call that answers send 32 makes the repeat send 33, so the session is cut. A session
that makes 32 calls and then ends its turn is judged by its document.

32 is a working figure, fitted at the first deployment. The host's wait budget stays zero, and the run's deadline and turn
cap stay the worker's limits.

**A second `Session` move.** The loop hosts one session a run. A course that asks `Session` again behind it ends the run
with `Ended::NoStep`, and no second child starts. Ahead of this ticket that move ended with `Ended::OutsideTest`, whose
line says that no session runs outside a test. `OutsideTest` stays the answer to a `Session` move of a run that was given
no hosting. `Plain` and `Triage` ask once.

**The act `replay`.** `check` in `crates/tod/src/peer/document.rs` admits a fourth document, `{"act":"replay"}`. It carries
no argument: the build and the seed are the bundle's. A `cause` beside it reads `Parts`, and every other member reads
`Form`. Under `Plain` a `replay` ends the session with no step, as an unknown act did. The goal file names the form, and a
unit row judges that text by `check`.

**The reproduction's form.** The payload's member `reproduction` is `null` or an object of three members in this order:
`job`, the id of the tool call; `event`, the id of its completion event; and `exit`, the exit code as a number. Host code
writes it from typed values. The job's raw result line stands in no payload.

**Two limits of this increment.**

- A failure seen again at another seed gets a second report and a second session. The word `repeat` comes from the exact
  rule alone, and a finding is its build, seed and invariant. A repeat that a session judges waits on a deployment's
  measured share of such reports.
- A refused provider call ends the run with no step, but for the first `Busy` of a call. No wait is stored behind the
  refusal. The kernel's restart bound
  grants the task again: eight grants with no step, then a rest between grants that doubles to a ceiling. Each such grant
  pays a session again. The first provider's measured refusals bring the stored wait back.

**The published sentences that this decision ends.** The landed files keep their bytes.

- #509: "A session holds no call budget; the run's turn cap ends an overrun." It stands for `Plain`. It ends for the
  triage course, since a run that reaches its turn cap ends with its calls charged and its task left running.
- `513-one-loop-reads-one-frame-at-a-time-and-one-refusal-ends-the.md`: "A session holds no call budget; the run's turn cap
  ends an overrun, so a session finishes only where its calls and its `Busy` repeats are at most the cap less two." It
  stands for `Plain`. The rows 5 and 8 of its table, the send of each call frame and the repeat behind the first `Busy`,
  stand for a session that has a send left.
- `522-the-peer-s-loop-takes-a-course-and-the-triage-course-is-a-ma.md`: "A session that never ends its turn ends by the
  run's turn cap where it keeps calling, and by the run's deadline where it is silent." The first half ends for the triage
  course. The second half stands.
- The same file: "The two repeats of #513 stay where they were: the loop repeats a provider call once for every course, and
  `Plain` alone repeats its step." It stands for every call that has a send left, and so for each call under `Plain`. A
  first `Busy` that answers send 32 of a triage session gets no repeat.
- The same file's table of the four events that the loop hands over. `Cut` is a fifth.
- The same file: "Under the triage course `Ended::NoStep` is also the ending of three ways out behind the wake context."
  With this ticket five ways out end so: those three, the cut and a second `Session` move. The first of the three names "an
  operation that is not `Confirmed`". By row W3 of this ticket the course requests a `Dispatched` row again, and an
  `Intended` row whose stored bytes the launch read.

For the act `replay` these end:

- #509: "The one admitted act is `quiet` (ruling 7; KTD16)."
- #509: "The form is `{"act":"quiet"}`."
- #509's companion: "The one document that passes is `{"act":"quiet"}`, with or without JSON white space around and inside
  it."
- `512-a-session-s-result-is-one-document-read-inside-and-checked-o.md`: "The form is `{"act":"quiet"}`, with or without
  JSON white space around and inside it." Its row on `Act` says "the act is another word than `quiet`, compared with regard
  to case".
- `522-a-judgment-is-one-operation-of-two-kinds-with-one-payload-fo.md`: "`check` in `crates/tod/src/peer/document.rs` admits
  three documents behind the stop reason `end_turn`: `{"act":"new"}`, `{"act":"new","cause":"<text>"}` and
  `{"act":"quiet"}`." and its row on `Act`, "a word other than `new` and `quiet`".
- The same file: "`reproduction` has no other form yet: the ticket that runs a replay brings it." The row on `reproduction`
  of its payload table gives the value `null` alone, and the object above now stands beside it.

#509's rule that a document counts behind the stop reason `end_turn` alone stands.
