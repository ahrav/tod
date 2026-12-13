# Witnesses count the commit and grant that took effect
Area: Simulation rig

This decision replaces the rules for rows 1 (stored), 2, 9 and 14 in `28-the-engine-s-witness-counters.md`
and the engine's grant-word timing in `26-the-fault-plan-answers-at-each-port-call-between-steps-and-a.md`.
The remaining rules in both decisions stand. These counters supply evidence for a run even when its oracle
is off, so each one must distinguish the required outcome from a request or a later retry.

| Counter | Evidence |
|---|---|
| `row1.stored` | A commit applies and advances the source's stored cursor to a position at or before its last push. The source numbers pushes consecutively from 1, so the length of its push log suffices. A move past that length counts nothing. |
| `row2` | The first applied commit of `commit_step` puts a wait named by the mark whose stored task is the lease's task, or puts an operation that the store held no record of just before the commit, whose stored task matches the lease's task and whose stored destination is one named by the mark. A step that puts again an intent stored before it counts nothing for that intent: the call rule passes such a step on a kernel that stores a new intent in a later commit than the handled marks, so the step shows nothing of row 2's wrong kernel. The engine reads each stored record outside its lock, with the oracle on and off alike. |
| `row9` | A task reaches `Done` after another worker takes it over from its crashed first holder. The fault plan reserves the crash before nesting to protect its crash budget. The witness records it when the engine grants the crash after nesting. A claim inside that nested step precedes the crash. |
| `row14` | The first attempted commit inside a `cancel_task` applies, its puts hold the marked task's key, and the stored task reads other than `Cancelled` just before the commit and `Cancelled` behind it. The engine makes both reads outside its lock, with the oracle on and off alike. A refusal by the store or a `FailBefore` grant consumes that attempt; a later success in the same verb counts nothing. A first attempt that applies under an `ApplyAndFail` grant counts. A retry whose first commit only closes the waits of a task already `Cancelled`, a commit that puts the task again once it is `Cancelled`, and a commit that leaves the task in another state count nothing. |

The engine records `delay` for a `FailBefore` grant, `duplicate` for an `ApplyAndFail` delivery and `crash` for
a `Crash` grant only when it returns the grant to the wrapper. The fault plan still reserves a selected crash
when it chooses the grant: the crash count, the dead slot and the refill delay stand before any nested step, so
the crash budget and the last-live-slot rule hold. A failure in a nested step can replace the selected grant with
`Crash`; that shutdown `Crash` lands no word.
A clock move before that failure still lands `delay`. An `ApplyAndFail` commit still lands `duplicate` only
on an applied adapter outcome. For a standalone call to `FaultPlan::at_call`, selecting and using the grant
are one action.

The engine takes a verb's defining commit from the commit's put keys, since the mark and the method alone also
fit an earlier commit inside the same mark. Episode 2's trigger for `dispatch`, the commit that moves the
operation from `Intended` (`26-how-each-episode-meets-its-trigger.md`), is met at a commit whose puts hold the
marked operation's key while the store holds that operation `Intended`; the trigger reads no fence, so a mark
that carries none still meets it. A claim's commit is the one whose puts hold the marked task's key: the engine
reads the replaced holder just before that commit and records the task's first claim behind it, so row 9 and
episode 3's first holder follow the commit that claims. A kernel that makes a further commit inside `dispatch`
or `claim` ahead of that one meets the episode at its send mark and keeps its first claim's token.
