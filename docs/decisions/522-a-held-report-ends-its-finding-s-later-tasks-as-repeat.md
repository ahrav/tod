# A held report ends its finding's later tasks as repeat
Area: Triage

Decisions B2 and B4 of the specification in issue 517. Every judged delivery ends with one of three words, and each pair
of word and ground has one source.

| Word | Source | Ground |
|---|---|---|
| `repeat` | the exact rule alone | `same-key` |
| `quiet` | a host rule for an empty delivery | `empty` |
| `quiet` | a session's checked act | `judged` |
| `new` | a session's checked act | |

**The exact rule.** At a wake with a bundle and no operation of the task, the course asks one keyed read ahead of any
session: the operation id of a `report` for the task's finding at the private destination. The course derives that id
from the wake context's task row, as the kernel does.

| Reply | Move |
|---|---|
| an operation that stands `Confirmed` | the suppression `repeat`, which names that operation |
| `Refused(Denied)` | a session |
| every other reply | `Exit` with no step |

`Confirmed` means that the destination returned a receipt for the write. The course trusts that row and makes no lookup
at the destination. The gate answers `Denied` for an absent row and for a row outside the task's read set. The id is
derived in the task's own compartment, so `Denied` reads as "no report stands" while the task's scope chain does not
change inside the run.

**One report a finding.** The operation id of a finding's task leaves the task out, so one compartment and one
destination hold at most one report for a finding. That holds with any count of workers.

**One line a judged delivery rests on one worker a store and on a scope chain that does not change inside the run.** With a
second worker, another task's report can be confirmed between the read and the request. With a changed chain, a confirmed
report can read as `Denied`. In both the kernel answers the request for `new` with the other task's report, and the task
would finish with no line of its own. No code checks either condition.

**The limit.** The key is the build, the seed and the invariant. A failure seen again at another seed is another finding:
it gets a second report and pays a second session. A session has no act for a repeat.

**What binds what.** A session's `new` is final for its finding, since later deliveries end `repeat` with no session. A
`quiet` stands under the task's own kind and never at the report's id, so a later delivery of that finding is judged
again.

**The published sentences beside this decision.** #509's companion says "`quiet` is the program's claim that nothing is to
be done, and it carries the authority to end its task with no effect; that increment's sampled suppressions judge it."
Under `Plain` that stands. Under the triage course a `quiet` ends its task behind one confirmed suppression at the
private destination. This ticket samples no suppression.

`512-a-session-s-result-is-one-document-read-inside-and-checked-o.md` says of the act `quiet`: "It sends no effect,
registers no wait and touches no other task, and the document names none." That stands for `Plain`. Under the triage
course the host sends one effect for it, the suppression, and the document still names none.
