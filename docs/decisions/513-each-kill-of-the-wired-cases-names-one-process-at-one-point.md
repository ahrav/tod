# Each kill of the wired cases names one process at one point
Area: Invariant tests

Three cases of `crates/tod/tests/start/wired.rs` end one process of a session by signal 9, and a fresh session then
finishes the task (KTD23 of #509). The peer and the link hold no store handle, so the store-handle control of
`5-the-kill-is-a-crash-at-a-commit-boundary.md` is not the tool here. The case's own process holds the worker and the
in-memory stores, so both outlive each kill.

KTD23 says of this method: "It is a test method and owes no decision file: it stands in the module doc of the wired
cases' file and in T2's description." The comment check refused three wordings of that doc, so this file takes its
place. Scope item 9 of #513 names three decision files for this ticket, and this is a fourth.

| Kill | Who receives it | The point of the exchange | Who sends it |
|---|---|---|---|
| inside a call, the peer | `tod peer`, the parent of the program's parent | the second sent call: its hold and its `request` entry are committed, its `output` entry and its settle follow | the hook of the model stand-in, on the worker's thread |
| inside a call, the link | `tod link`, the program's parent | the first sent call, at the same point | the same hook |
| ahead of the step | the test binary of the target `start`, which runs the library's loop as the peer | behind the end of the link's output, inside the hosting's end, ahead of the write of `CommitStep` | the process itself, by the landed `kill9_self` |

**How a process is named.** The scripted program writes a report ahead of its first post. It holds the process id and
the start time of the program's parent and of that parent's parent. The hook sends the signal only where the landed
`Identity` finds a process of both, counts itself and returns. Ahead of the signal it reads the named process's parents
from `/proc`: the peer stands one step below the case's own process and the link two steps, and any other place fails
the case. It waits for nothing, since the runner reaps the peer from the worker's own thread.

**What a case reads at the end of the killed run.** The link's kill ends the run as `PeerGone` behind 2 relayed
requests, and the kill ahead of the step as `PeerGone` behind 4. The peer's kill has two ends, `AnswerFailed` behind 2
or `PeerGone` behind 3: the runner's reader thread records the end of the peer's output, and it races the worker's own
thread at its `answer`. The case admits both by name. A relayed request is one that the worker answered with the run
going on: the wake context counts as one, and the finishing step does not count.

**What a case reads behind the fresh session.** The case moves the store's clock once, past the lease's expiry, and sets
the launch of the fresh session. It then reads five records: the task is `Done` and its goal event `Handled`; one step
committed in the whole world; two runs started; the bodies that the stand-in's `forwards()` holds, in order; and the sum
of the costs of the task's trace entries, which equals the scope's settled spend. The two kills inside a call also read
that the hook sent one signal.

**What no case reads.** The refusal of a reused process id. That the link ended the program behind the peer's kill,
which a case of `crates/tod/tests/link.rs` holds.

**What a red case leaves.** Each case drives the worker on its own thread, and the landed drive fails the case where 20 s
pass with no progress. That panic unwinds through the worker, whose drop stops the run, so the peer ends with the case
and the link and the program end behind it.
