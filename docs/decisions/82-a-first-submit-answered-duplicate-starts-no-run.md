# A first submit answered Duplicate starts no run
Area: Worker loop

This departs from the waking step (3) of #82, which enters the running phase on `New` or `Duplicate` alike, and it
replaces the sentence "`NotStarted` means no submit answered `New` or `Duplicate`" of
`82-the-worker-keeps-the-submitted-run-and-each-source-s-scan.md`. The decision panel did not confirm the decline
of review findings C10 of round 1 and C14 of round 2 on pull request 151, and the lead took the change.

`Worker::wake` counts a `Duplicate` as a started run only where the submit repeats this wake's own submit after an
unknown outcome. A `Duplicate` answered to a wake's first submit ends the wake as `NotStarted`. The worker clears
the run id it held, so that pass, a later seeking pass and `Drop` call no `stop` under the id, and no pass polls
the run or relays a request of it. The task stays `Running` under the worker's lease, listed one millisecond past
its expiry, and the next wake mints another id.

The ground: `Duplicate` says that the runner accepted work under the id earlier, and says nothing on the task or
the submitter of that work. `InMemoryRunner` keys a run by its correlation id alone. The worker mints the id from
its own clock and one entropy draw, and two port families built from one seed mint equal ids
(`one_seed_mints_the_same_first_ids` in `crates/tod-core/src/ports/wiring.rs`), so two workers that share a runner
can submit one id for two tasks with no chance collision. Before this change the second worker polled the first
worker's peer, answered its requests under the second lease from the second task's rows, and stopped it.

The limit: the rule judges a wake's first submit alone. After a submit with an unknown outcome the wake cannot
tell its own accepted run from another submitter's run under the same id, so a `Duplicate` on the repeat enters the
running phase, as the case `unknown_submit_starts_one_peer` requires. A first submit that fails `Unavailable` or
`Refused`, and the third unknown submit of a wake, still end with one `stop` of the submitted id, which reaches
another submitter's run where one stands under that id. Ownership of an id across every submitter of one runner
needs a rule of the runner port, which belongs to another unit.

The case `duplicate_first_submit_ends_the_wake` of `crates/tod-kernel/tests/acceptance_p5_loop.rs` takes the id
from a fixture of the same seed that makes the same calls, seeds the runner with a run of another task under it,
and requires the wake to end `NotStarted` after one submit of that id, with no write after the submit. The seeded
run's log stays empty, also after the worker is dropped and after the worker's next wake starts a run under
another id: no poll handed its request over, no answer reached it and no `stop` named it.
