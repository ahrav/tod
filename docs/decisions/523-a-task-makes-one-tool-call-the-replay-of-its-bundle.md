# A task makes one tool call, the replay of its bundle
Area: Triage

Decisions B15, B16 and B29 of the specification in issue 517. A session's act `replay` makes the triage course ask one
tool call with a command that host code writes. The kernel stores the wait of the call ahead of its submit. The course
then parks with a step that lists no event, so the bundle's event stays `Pending`. Behind the settlement of the wait a
fresh session judges.

**The replay's standing** decides whether the act is admitted and what the report states. The course computes it at the
wake from the context's waits and the inputs. No session is handed it.

| Waits of the task | Read (d) of the inputs | Standing |
|---|---|---|
| none, and the build passes the grammar below | | allowed |
| none, and the build does not pass | | unavailable |
| one `Completed` | an exit code of that wait's job | done, with the exit code |
| one `Completed` | untyped | unavailable |
| one `Completed` | nothing, or an exit code of another job | the run ends with no step |
| one `TimedOut` or `Cancelled`, or more than one wait | | unavailable |

A `replay` is admitted under "allowed" alone, and else ends the run with no step. A report states a reproduction under
"done" with an exit code other than 0, and else states none. The fifth row is judged ahead of the read of the report, so
no session is paid behind a result that was not read. The compare of the job's id there is an addition to the
specification's table: one task holds one wait, so the two ids differ only in inputs that a caller built.

**An open wait parks ahead of every other row of the wake.** The host's wait budget of zero refuses a provider call beside
a wait that the same run stored, and refuses none beside a wait of an earlier run. So the course's first row is what keeps
a session away from an open wait.

**Why one call a task.**

1. The worker's waking pass submits a stored call whose job is gone again, under its stored id. A kill between the call's
   commit and its submit leaves no settled wait for a second call to answer.
2. The kernel refuses a second call behind a `TimedOut` wait while the task's instance stands at its limit.
3. One call a task bounds what a session's act can run.

The kernel admits a further call on a live instance, so the standing alone holds this rule.

**A refused park ends the run with no step.** A worker's take-in can settle the wait between the tool call and the park,
and the kernel refuses a park with no open wait. The course asks nothing further. Behind the lease's expiry a fresh launch
reads the result. A second wake context in the same run would be judged on inputs that were read ahead of the run and
hold no result. The cost is one grant with no step and at most one lease term, at most once a task.

**The command** is byte 1, the sandbox port's `COMMAND_V1`, then the build, one space and the seed's decimal digits. A
build passes with 1 to 256 bytes, the first an ASCII letter or digit, the rest ASCII letters, digits, `.`, `_` and `-`.
The first byte's rule closes a path step and an option, `..` and `-rf`. `command` in `crates/tod/src/triage/replay.rs`
checks the grammar where it writes the bytes. A bundle whose build is outside the grammar is still judged, with no replay,
and its report holds the build as text.

**The result** types only as the exact bytes `exited ` and a decimal number from 0 to 255, with no leading zero and
nothing behind it. A line is not trimmed. `not started: no checkout`, `timed out` and `lost` do not type. The sandbox port
leaves both forms to its adapter, and no adapter writes a result line yet: these forms are what the first one meets.

**What a reproduction says.** The one job of the host's command ended with that exit code. It does not say that the
report's invariant is what failed. A build that fails for another cause reads the same.

**An answer names the row that was asked.** The course compares the operation id of each answer with the id that it asked
for: the row behind the read of the finding's report, and the effect behind a judgment. A confirmed row at another id ends
the run with no step. The decision panel bound this rule on 26 December 2026 in its pass on a finding of ticket 522's
review.

**The sentences of ticket 522 that this decision ends.** Each file keeps its bytes. The sentence is from
`522-the-peer-s-loop-takes-a-course-and-the-triage-course-is-a-ma.md`: "The course reads no wait, makes no tool call and
holds no call cap." It now does all three. That file's sentence that "The triage course repeats no request." stands, for
the tool call and the park too.
