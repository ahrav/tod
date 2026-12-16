# The waking pass repeats a contended read
Area: Worker loop

In the first waking pass of a wake the worker calls, in this order, `reconcile_task`, `wake_context`, the mint
of the submit's id, the mint of the run's id, `jobs` and `begin_run`. The worker's own call of `wake_context`
and its call of `begin_run` are now each called again while they answer `Contended`, eight calls of each at
most. The repeat runs through `Kernel::attempt`, the kernel's own loop of plans, so the bound is the kernel's
count of plans, `ATTEMPTS`, and no second constant enters. A call that answers anything but `Contended` ends the
repeat with that answer, and past the bound the repeat answers the kernel's own `Contended`. `reconcile_task`,
the two mints and `jobs` run once, as before: `jobs` checks no version and answers no `Contended`, and a wait
that settles between `jobs` and `begin_run` is judged again inside `begin_run`.

The reason: since ticket 174 a settlement of a wait of a running task whose woken bit is clear puts the task's
row and sets the bit (row C11 of `174-one-stored-bit-on-the-task-turns-a-park-behind-a-settlement.md`), so
`wake_context` answers `Contended` where that put lands between its read of the task and its version check (row
C14). The waking pass called
`wake_context` once, and `begin_run`, which reads the wake context again for the checkpoint, once. Such a
settlement ended the wake `NotStarted`, and the task stayed `Running` under its lease with no run until the
lease expired, up to one term of 30,000 ms. Both calls are repeated because both reach the same one-pass read; a
repeat of `wake_context` alone leaves the same window open inside `begin_run`. A repeat of `begin_run` is safe:
a `Contended` answer of its inner read comes ahead of its blob put and its commit, and the first committed
checkpoint of a run stands. `begin_run` answers `Contended` at one more place, behind its blob put and its
commit, where the store refuses the commit on the checkpoint's key and a second read finds no checkpoint; a repeat
from there puts and commits again under the same id, and it can leave one more blob that no entry names, since
only equal bytes in one compartment make one blob. Where the store refuses that commit at every call, the pass
makes eight blob puts and eight refused commits. The waking pass meets the two other `Contended` answers of
`begin_run` only past their premises. Its lease read answers `Contended` where the token it reads differs from
the lease's and the fence then finds them equal; the pass's lease comes from the same wake's claim and tokens
only rise, so a moved token answers `LeaseLost`. The admission of a stored checkpoint, which takes up to eight
snapshots of its own, runs where a checkpoint of the task stands at the run's id; the pass mints that id just
ahead of `begin_run`, and every `Contended` exit of `begin_run` leaves no checkpoint at its key. The eight calls
bound the calls of `begin_run`, and the admission's snapshots inside one call keep the admission's own bound. A
repeat of the whole waking pass would also repeat the destination lookups of `reconcile_task`, two id draws and
the sandbox probes of `jobs`.

What a repeat costs, on a context of one scope and one page for each part: a repeat of `wake_context` makes 3
point reads (the task, its scope, and the task again at the check that finds it moved) and 3 page reads (the
operations, the waits and the pending events), and a repeat of `begin_run` makes 5 point reads (its lease read
and its lookup of the run's checkpoint ahead of those of its `wake_context`) and 3 page reads. These counts hold
where the task's row moved: the check stops at the task. They are the reads of the attempt that fails, which the
first case counts as the pass's reads beyond those of an uncontended twin. The figures that follow are read from
the code, and no case counts them. Where the task's row holds and only its scope's row moved, the check reads the
scope again as well, and each repeat makes one point read more, 4 and 6. A repeat reads the whole context again,
so on a larger context its page reads grow with the rows of each part, at most 64 rows a page and one page more
where a part ends on a full page, and its point reads with the scopes of the chain. A repeat that fails inside
the context read commits nothing and puts no blob, and the two mints and the probes of `jobs` stand outside the
repeated calls. A settlement puts the task's row where it finds the bit clear, and a second settlement finds the
bit set, so the settlements of one wake cost one repeat at most, and that one only where the put lands between a
read of the task and the check; a cancel or a put of a scope row in that window costs one each. Past the bound
the wake ends `NotStarted`, as every
failed step of the waking pass does: the worker leaves the task `Running` under its lease, and while no cancel
and no claim of another handle moves it, the task is listed one millisecond past its expiry. The relay's
answer to a run's own request of its wake context is unchanged: a `Contended` read is answered busy, and the run
asks again.

The sentences this entry narrows:

- `174-one-stored-bit-on-the-task-turns-a-park-behind-a-settlement.md`: "a `Contended` answer of `wake_context`
  is repeated; no kernel check holds that rule". The worker's waking pass now keeps that rule for its own two
  calls, and two cases hold it there. For a run's own reads of its wake context the rule stays the host's.
- `84-the-waking-pass-mints-a-run-id-and-stores-the-run-s-checkpoi.md`: "An error of any of the three ends the
  wake with no run, as an error of `reconcile_task` does." That holds for every error but a `Contended` answer of
  `begin_run` inside the bound, which the pass repeats.

The cases, in `crates/tod-kernel/tests/acceptance_p5_loop.rs`.
`acceptance::p5::settlement_inside_a_waking_read_starts_the_run` stores a due open wait of the task behind the
claim pass and has another kernel handle settle it by its timeout behind a read of the task's row: in the first
leg behind the first read, which is the worker's own `wake_context`, and in the second behind the fourth, which
is `begin_run`'s `wake_context`. Each leg asserts that the pass answers `Started`, that the hook ran, that the
task is `Running` with its bit set under the claim's token and expiry, that the wait is `TimedOut`, that one run
is submitted and that the next pass relays the run's read. It also asserts that the pass made the point reads,
page reads, commit attempts and blob puts of the same wake with no settlement inside its pass, the wait settled
ahead of the pass in the first leg and left open in the second, plus the reads of one repeat and no commit attempt
or blob put of its own; `jobs` reads the call note of each open wait, so each twin holds the wait in the state
that `jobs` finds in its leg. Each leg also asserts that the pass drew from the worker's entropy as often as its
twin, the two ids and none for the repeat: both fixtures hold the same stream, and their next draws are equal.
`acceptance::p5::waking_read_contended_eight_times_ends_the_wake` has two retry legs and two error fixtures. In the first
leg another handle puts the task's row behind the first read of it by each call of the worker's own
`wake_context`, eight times: the pass answers `Ended(NotStarted)` after 16 reads of the row. In the second leg the
put lands behind the second read of the row by each call of `begin_run`, the read of its inner `wake_context`,
eight times: the pass answers `Ended(NotStarted)` after 26 reads of the row, 2 by the worker's own `wake_context`
and 3 by each call of `begin_run`. Each leg asserts that the row is equal but for its version, which moved by
eight, that the worker's store saw no commit attempt and the blob store no put, that no run was submitted and no
stop called, that the ended wake drew no id in the first leg and the two ids once in the second, against a twin
fixture that made the claim pass alone, and that a later pass starts the run once the task is listed one
millisecond past its expiry. The third fixture fails `begin_run`'s lease read, its first read of the task's row,
as `Unavailable`: the pass answers `Ended(NotStarted)` after 3 reads of the row and one fault, with no run
submitted and the store equal, so an answer of `begin_run` other than `Contended` ends its repeat at that call.
The fourth fixture forces all eight outcome commits of `reconcile_task` to conflict. The wake ends `NotStarted`
after eight commit attempts, with the operation still `Dispatched` and no run submitted.
No case observes a `Contended` answer of `begin_run` after its checkpoint write or counts the reads of a repeat
behind a moved scope or on a larger context. The landed case `acceptance::p5::failed_waking_read_ends_the_wake`
holds that a failed read of the worker's
own `wake_context` ends the wake with no repeat.
