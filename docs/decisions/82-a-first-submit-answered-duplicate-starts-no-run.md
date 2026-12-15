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

A wake's first submit that fails `Unavailable` or `Refused` ends the same way, by finding C1 of the third review
round on pull request 151. The runner port states that such a call accepts nothing and changes nothing under the
id, so the wake holds no run: the worker clears the id and calls no `stop`. This qualifies the sentence "At every
end the host calls `stop` once, where a `submit` was made under the run's id" of
`82-the-worker-is-a-value-its-caller-steps-and-its-relay-answers.md`: the `stop` follows a submit that accepted the
work or may have accepted it.

The limit: the rule judges a wake's first submit alone. After a submit with an unknown outcome the wake cannot
tell its own accepted run from another submitter's run under the same id. A `Duplicate` on the repeat enters the
running phase, as the case `unknown_submit_starts_one_peer` requires, and a repeat that fails `Unavailable` or
`Refused`, like the third unknown submit of a wake, ends with one `stop` of the submitted id. Where the unknown
submit was dropped and another submitter's run stands under that id, the poll, the answers and the `stop` reach
that run. Ownership of an id across every submitter of one runner needs a rule of the runner port, which belongs to
another unit.

The case `duplicate_first_submit_ends_the_wake` of `crates/tod-kernel/tests/acceptance_p5_loop.rs` takes the id
from a fixture of the same seed that makes the same calls, seeds the runner with a run of another task under it,
and requires the wake to end `NotStarted` after one submit of that id, with no write after the submit, for a first
submit answered `Duplicate` and for one that fails `Unavailable` or `Refused`. The seeded run's log stays empty,
also after the worker is dropped and after the worker's next wake starts a run under another id: no poll handed its
request over, no answer reached it and no `stop` named it. `refused_submit_ends_the_wake` requires no `stop` after
a failed first submit, and one `stop` of the id where the submit fails behind an unknown one that the runner
applied.
