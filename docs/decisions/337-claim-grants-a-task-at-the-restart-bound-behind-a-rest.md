# Claim grants a task at the restart bound behind a rest
Area: Kernel verbs

This amends the rule of `215-claim-refuses-a-task-at-the-restart-bound.md`, which keeps its bytes. The decision
panel ruled on 17 December 2026 that a stand at the restart bound ends by time, and that the ticket which builds it
amends rule R9 and catalog record CL-8 of #209 by name; `337-the-sentences-that-a-stand-ending-by-time-ends-or-narrows.md`
quotes each sentence that this change makes false and ends or narrows it.

**The rule.** A task takes 8 grants with no committed step between them. Another worker's claim answers
`LeaseHeld` through the last lease's expiry and the seek lists the task from one millisecond past it, so on the
service those grants come at the pace of the leases; the holder's own claim below the bound is granted under its
live lease. A claim of a
task whose `grants_since_step` stands at or above `RESTART_BOUND`, 8, takes the refusal's note path while the
store's clock stands at or before the expiry of the task's last lease plus its rest: it answers `RestartBound` where
the stand's note stands or its note commit applies, and otherwise as the order below states. Once the clock stands past that time
the claim is judged as a claim of a task below the bound: where no other answer holds it is granted, through the
one commit that every grant makes, a check of the store's row at the version read and the task's put at its
version. The test is the private `resting` of `crates/tod-kernel/src/leases/mod.rs`; the rest's length is
`tod_core::verbs::rest_ms` of the count.

**The order of `claim`'s answers** (CL-9, with one clause narrowed): the store's row (`Paused`, or `Unavailable`),
an absent task `NotFound`, a done or cancelled task `IllegalTransition`, half a lease `NotLeased`, the clock read,
another worker's live lease `LeaseHeld`, a resting task `RestartBound`, then the two `OutOfRange` checks of the
token and the expiry. So a claim under the store's pause is refused at a rest's end as at any other time, a pause
that commits inside the grant's commit fails it, a cancelled task takes no claim, and the holder's own claim under
the live lease of a grant behind a rest answers `RestartBound`. This is the order of the checks inside one attempt;
behind a resting task's refusal, the note's lookup, blob put and commit answer as
`215-claim-refuses-a-task-at-the-restart-bound.md` states (`Unavailable`, `OutOfRange`, `Contended`, or a fresh
attempt behind a commit that conflicts).

**The count.** `Task.grants_since_step` is the number of grants since the task's last committed step. A grant
stores the count it read plus one, so the count passes the bound; the raise saturates, so a count at `u32::MAX`
stays there. A committed step of any end stores 0, and every other put of a task row carries the count it read,
as #215 has it. The count does not fall on a confirmed send, on a stored outcome or on any other write than a step:
in two of the rig's four runs of `337-the-rig-s-clock-moves-past-the-rest-of-a-task-at-the-bound.md` the eight
grants span a confirmed send. #215's entry says that the count "counts the grants since the task last made
progress"; the count is the grants since the last committed step, and a wake that makes progress with no committed
step adds one.

**What the rest reads.** The task's count, the expiry of its last lease and the store's clock, and no error of the
pass, so it treats every road to the bound alike. The rest counts from the stored expiry: a renewal under the last
grant's token moves the expiry and the rest with it. A row at or past the bound that holds no expiry, which no verb
writes, or whose expiry plus its rest passes `u64::MAX`, is refused as on the base. The length of the rest comes
from the count alone, so no record gains a field and the stored form of `Task` stands.

**The figures.** The core holds `REST_TERMS`, 10, `REST_BASE_RESTS`, 2, and `REST_CEILING_TERMS`, 320, beside
`RESTART_BOUND`, and no stored byte holds them. The count's excess over the bound, less one, gives the number of
doublings. By the count that the claim reads:

| The count | 8 | 9 | 10 | 11 | 12 | 13 | 14 and above |
|---|---|---|---|---|---|---|---|
| The rest in lease terms | 10 | 10 | 20 | 40 | 80 | 160 | 320 |

The base is 300,000 ms and the ceiling 9,600,000 ms (2 h 40 min) of the store's clock. The figures come from the
ticket's trial, a scratch build of the default branch at `a2ecd7f8`, and the rows of the measurement branch
`tod/tod-1/outside/explore-measure-sensitivity/bet-13` (commits `e6ccae0b` and `0cb5af8c`), whose file
`crates/tod/tests/serve_bound.rs` runs the service's loop over its on-disk stores on a made clock, an idle wait
moving it one lease term and one millisecond. No file of that branch lands.

- *Ten at the base.* Under a scratch form of the rule with a fixed rest, a rest of five lease terms fails the landed
  case `acceptance::claim_bound::status_lists_a_task_at_the_bound_until_its_cancel`, and ten and twenty fail none.
- *Two rests at the base.* The count cannot tell a run that failed from a wake that never reached a run, or from a
  wake that made progress with no committed step: a grant whose answer was lost, a start that died at its claim, a
  run that sent its effect and exited and finishes at its next wake. Behind a fault repaired inside the first rest,
  the wake that finishes a task comes 21 idle waits (each 30,001 ms of the made clock) behind the wake that sent its
  effect where the rest doubles from the first grant past the bound, and 11 under this schedule, as under a fixed
  rest.
- *320 at the ceiling.* One task under a fault that stands a day (2,880 lease terms), on the day row with its
  length doubled, with the runner refusing each submit:

| The rest | Claims, day one | Claims, day two |
|---|---|---|
| fixed at 10 lease terms | 269 | 261 |
| 10, 10, then doubling to 160 | 29 | 18 |
| 10, 10, then doubling to 320 (this entry) | 21 | 9 |
| 10, 10, then doubling to 640 | 18 | 4 |

  Each claim of these rows is a wake that ends before a step; where the run itself starts and ends with no step,
  each is a started run. At 320 the claims of day one follow the waits 0 to 7, 18, 29, 50, 91, 172, 333, 654, 975,
  1,296, 1,617, 1,938, 2,259 and 2,580. The ceiling halves the standing cost against 160. With no renewal, the
  longest time from a fault's end to the first millisecond of the store's clock at which the rest's check clears is
  the ceiling, one lease term and one millisecond, about 2 h 40 min 30 s, against 5 h 20 min 30 s at 640: `claim`
  refuses through the stored expiry plus the rest. A grant follows at a later claim that reaches the task and whose
  other checks and commit pass, which the idle wait, a held run and pages of resting tasks ahead can delay.
- A task that is making progress pays the base rest: a committed step sets the count back, and the next stand
  starts at ten lease terms.

Weighed and not taken: a stored time of the next grant, which is a new field of a day-one record and a change of
its goldens; and a doubling from the first grant past the bound, which charges a wake that made progress with no
committed step a doubled rest.

**The roads to the bound.** Six roads bring a task to 8 grants with no committed step, and the rest treats them
alike:

- eight wakes that end before a step: a store read, the checkpoint's blob put or the runner's submit that fails;
- eight starts of the worker's process that die at their claim;
- eight grants whose commit applies and answers `Unavailable`, which leave no checkpoint entry and no claim that the
  worker saw;
- eight takeovers of a lease past its expiry from a holder that is slow and has not crashed, by another worker or by
  the same one, with no fenced verb: the road of the rig's four seed lines, 32 of whose 32 grants are such
  takeovers;
- a run that ends with no step for its own reason, eight times;
- under #306, landed by pull request #321: a seeking pass whose take-in's
  acknowledgement fails on a dead spool still claims in the same step, the service ends at status 1 with the reason
  `stores`, and the grant is spent with no step. No case of this ticket runs that road.

A sweep on the branch `tod/tod-1/outside/explore-rig-seed-search/bet-8` at `877f2d0f`, measured on `a2ecd7f8`,
found that the rig's listed cases reach 8 grants between two committed steps at four seeds of 65,536; with the
bound lifted in a scratch copy all 524,288 lines pass, 44 runs reach eight grants or more between two committed
steps, 20 reach nine, and the greatest run is 12. #215's entry put the figure 8 above "the greatest run of grants
without a committed step in the workspace's tests", 5 at commit `74ab22e`; the rig's listed cases reach it at
the four seeds above, and with the rest each of those tasks steps again inside its run.

A later rule that reads the errors of a pass names both `KernelError::Unavailable` and
`KernelError::Trace(TraceError::Port(_))`, since a refused blob put inside the checkpoint reaches the waking pass in
the second form.

**What it keeps of #72's rule.** #72's condition that a task's restarts are bounded, which #215 met with a count
that an operator's cancel or a step alone lifted, is kept as a throttle with the alert: eight grants, on the service
at the pace of the leases, and then one grant a rest. In the trial's day row a task that never steps took 21 claims
in its first day and 9 in its second. Once its count stands at 14 or above, the store-clock readings of two
successive grants' claims stand at least the ceiling, one lease term and one millisecond apart, so at most 9 such
readings fall in a day; the commits that follow them can fall closer. Only grants raise the count and with it the
rest; a committed step sets it back, and a cancel ends the task. The reading in which an operator's act alone lifts
the count returns with the first run whose
requests a model's output chooses.

**The cost, in port calls.** In an attempt with no conflicting commit, a claim of a resting task makes three gets
and one clock read, and the first of a
stand one blob put and one commit more, as a refusal at the bound made them before. A grant behind a rest makes two
gets, one clock read and one commit of one check and one put, as every grant. The seek's cost stands in
`337-a-seeking-pass-reads-on-past-pages-of-resting-tasks.md`. `recovery_throughput` is the one measure whose timed
span calls `claim`, and each of its claims grants a task below the bound and does not reach the rest's test.
