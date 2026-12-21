# Two changed expectations, each named with its order
Area: Invariant tests

Two cases of the first milestone hold an expectation that a commit changed by its ticket's own rule. When each
change landed, no published ticket, specification or decision entry named the case with its old and its new
expectation. This entry names each one with its case, the commit that changed it, the old expectation, the new
one and the sentence of the entry file that orders it. Both cases stand as they are, and this entry replaces no
earlier file.

The first is the case `acceptance::p5::wait_settled_behind_the_probe_is_not_submitted` of
`crates/tod-kernel/tests/acceptance_p5_takeover.rs`, in its leg whose page of the task's open waits also holds an
open wait of another task. The commit `dd9ac8a9` changed the leg on the branch of ticket 288, ahead of that
ticket's landing; the old lines are `dd9ac8a9^:5151` to `5162`, and the later commit `f8299bc5` of that branch
fixed the count of probes at one. The old expectation: the waking pass starts its run, the sandbox is probed for
the task's own job twice, `Gone` and then `Live`, the task's own call is submitted once more, and the other task's
wait stays `Open`. The new expectation: the pass ends `NotStarted`, the sandbox is probed once, for the task's own
job, which reads `Gone`, nothing is submitted, and both waits stay `Open`; behind a page that holds the task's own
waits alone, the next pass submits the call. The entry
`288-a-stored-tool-call-whose-job-is-gone-is-served-again.md` states the expectation at its lines 25 to 26:

> `jobs` answers `Unavailable` for a page row that is no `Open` wait of the task it reads, so the wake ends ahead of any probe of that row.

It holds its rule at its lines 243 to 245, in its item on `81-run-tool-and-ask-person-have-bodies-and-jobs-and-job-log-joi.md`:

> The same entry's "It pages the task's `Open` waits to the end and reports, for each at whose derived tool-call id a note stands": `jobs` now reports a note that stands in its wait's compartment and cites that wait alone, and answers `Unavailable` for a page row that is no `Open` wait of its task.

The second is the case `a_log_that_the_step_cannot_read_or_open_refuses_the_call_and_copies_no_frame` of
`crates/tod-store-sqlite/src/tests.rs`, a landed case, in its branch of a process that reads past mode bits. The
commit `4938de8a` changed it on the branch of ticket 293; the old lines are `4938de8a^:5667` to `5674`. The old
expectation: the call's syncs are the log's at 0 bytes and the directory's. The new expectation: the call's syncs
are the log's at its full length, the log's at 0 bytes and the directory's. The entry
`293-the-first-use-step-writes-the-log-again-before-it-copies-a-f.md` orders it at its lines 37 to 38, the fourth
of the step's five acts:

> It reads those bytes through the descriptor in pieces of at most 1 MiB (`PIECE`), writes each piece back at its own offset, and syncs the log through the function that takes the step's other syncs.
