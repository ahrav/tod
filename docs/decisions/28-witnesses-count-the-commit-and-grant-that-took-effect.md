# Witnesses count the commit and grant that took effect
Area: Simulation rig

This decision replaces the rules for rows 1 (stored), 2, 9 and 14 in `28-the-engine-s-witness-counters.md`
and the engine's grant-word timing in `26-the-fault-plan-answers-at-each-port-call-between-steps-and-a.md`,
and it narrows episode 2's triggers at `register_wait` and `request_effect` in
`26-how-each-episode-meets-its-trigger.md` from any writing commit under the mark to the defining write of the
lease's task, as rule 1 below states it. The remaining rules in the three decisions stand. These counters supply
evidence for a run even when its oracle is off, so each one must distinguish the required outcome from a request
or a later retry.

| Counter | Evidence |
|---|---|
| `row1.stored` | A commit applies and advances the source's stored cursor to a position at or before its last push. The source numbers pushes consecutively from 1, so the length of its push log suffices. A move past that length counts nothing. |
| `row2` | The first applied commit of `commit_step` puts a wait named by the mark whose stored task is the lease's task, or puts an operation whose stored task is the lease's task and whose stored destination is one named by the mark at which the store held no operation of the lease's task just before the commit. A step that puts again an intent stored before it, or that puts an operation of another effect kind at a destination where the task already holds one, counts nothing for that destination: the call rule reads whether the task holds an operation at the marked destination, and it passes such a step on a kernel that stores a new intent in a later commit than the handled marks, so the step shows nothing of row 2's wrong kernel. The engine reads the task's operations just before the commit and each stored record behind it, outside its lock, with the oracle on and off alike. |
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

The engine takes a verb's defining commit from what the commit proposes, since the mark, the method and the
put keys also fit an earlier commit inside the same mark. The port wrapper hands the engine, beside a commit's
put keys, the id, the task, the proposed state and the destination of each operation the commit puts
(`ports::Call::operations`). Three rules follow.

1. Episode 2's trigger (`26-how-each-episode-meets-its-trigger.md`) is the defining write of the lease's task.
   It reads what a commit proposes, whose record that is and whether the store holds it already. For `dispatch`
   it is met at a commit that proposes `Dispatched` for the marked operation under the lease's task while the
   store holds that operation `Intended` under the same task. For `register_wait` it is met at a commit that
   puts the marked wait while the store holds no wait under that key; the engine reads the key just before the
   call, outside its lock, with the oracle on and off alike. For `request_effect` it is met at a commit that
   puts an `Intended` operation of the lease's task at the marked destination. No trigger asks for a fence, so
   a defining write that carries none still meets the takeover. A commit inside the mark uses up no episode
   where it puts the marked operation again as `Intended`, puts the marked wait over a stored one, puts an
   operation that another task owns in the store or in the proposal, or puts another record. A kernel that
   makes such a commit ahead of the defining one meets the episode at the defining one, and row 13 counts
   behind that commit's refusal.
2. A claim is the commit that raises the token. The engine reads the stored holder and token just before a
   commit of `claim` that puts the marked task, and it takes the commit as the claim only where the stored task
   then names the claiming slot's worker under a token above the one read before. Both reads stand outside the
   engine's lock, with the oracle on and off alike. The task's first claim is recorded behind that commit, so
   row 9 and episode 3's first holder follow it, and a put that leaves the task's token and holder as stored
   records no first claim. The row 13 watch is armed by that read as well: episode 2 starts it behind its
   nested claim only where a commit of that claim was taken as the claim of the marked task by the other slot.
   A commit inside the nested claim that raises the token and leaves the holder as stored, or that puts
   another record, starts no watch, and the fence the first holder then meets counts nothing.
3. Row 2 credits a destination the task held no operation at, as the table states.

One limit stands. A fenced put of the lease's task's own stored intent, unchanged, inside a `request_effect`
mark ahead of the kernel's call still takes the episode and counts `row13.request_effect`: the reference
kernel's own repeated request puts an `Intended` operation over an `Intended` one, and the engine cannot tell
the two by state.
