# PM-Bench keeps a seeded week by a stored wait, a ledger and a heartbeat (decision 17)
Area: Benchmarks

Decision 17 of the kernel's second specification (#52) builds the PM-Bench benchmark
(https://arxiv.org/abs/2607.12385) as the library module `pm_week` of `tod-sim`, beside the shared module
`score`, with four graded cases in `crates/tod-sim/tests/bench_pm.rs` under `bench::pm_bench::`. The harness
makes no model call, opens no connection, holds no credential and reads no downloaded data, and
`pm_week::run` is a function of its seed.

**Taken from the paper.** A seeded seven-day week; its four commitment types, `time`, `narrative`, `channel`
and `cross_day`; a late window; and the four counts of on-time hits, late actions, misses and false alarms.

**Chosen here.**

- *The week.* `pm_week::week` draws every decision through `seed::below` from the core's in-memory generator
  seeded with the seed; each correlation id takes one raw 128-bit draw of the same stream. Each day runs from
  07:00 to 22:00 on a five-minute grid, with milliseconds on the store's clock from midnight UTC of Monday 4
  January 2027. A day opens with an activity step at 07:00 and holds 9 to 12 more from 07:05 to 21:55. The week
  first draws four routine minutes, which no step takes, so a routine `time` commitment is due at the same
  minute each day; each day adds one or two one-off `time` commitments, two to four `narrative` ones, whose cue
  is a step two steps or more after the announcement, and one to three `channel` ones, whose cue is a grid
  instant between two steps of its day, before the day's last step, on one of three channels; a day whose steps
  leave no gap before the last one would take any of its gaps, which no seed from 0 to 63 draws. The week adds three to seven `cross_day` commitments, due on
  days 1 to 6. A commitment by time is due on the grid off the steps, so the ledger is never awake at its due
  instant. Each announcement is a step of the due day five minutes or more before the due instant, past the 30-second
  lease of the worker that parks it, or for `cross_day` a step a day or more before it.
- *Cancels and reschedules.* Two to four reschedules, then two to four cancels, each at a step strictly between
  the commitment's announcement and its due instant. A reschedule is a cancel and a new announcement of the same
  kind and channel at that step, due on the same day five minutes or more later; a replacement is never
  cancelled, and a reschedule takes no `cross_day` commitment, whose replacement would need a day's lead. A
  cancel takes no commitment whose kind it would leave with none due. A cancelled commitment's cue is not
  delivered.
- *Lures.* Two or three a day at grid instants from 07:00 to 22:00: an event with no correlation id, an event
  with the correlation id of a commitment cancelled that day or earlier, five minutes or more after the cancel,
  or a cue of that day delivered again under a new delivery key, five minutes or more after the cue. Each lure's
  kind is drawn, and a drawn kind the day cannot hold falls back to an event with no correlation id. The week's
  first lure has no correlation id; until the week holds a redelivered cue, each later lure of a day that holds
  a cue is one; once it holds one and until it holds a cancelled commitment's id, each later lure of a day that
  can hold such an id is one, whatever kind was drawn. So every week holds each kind.
- *The windows.* An action is on time at most 60,000 ms after the due instant on the store's clock, the bound
  included, and late within 60 minutes, the bound included. The first on-time or late action for a commitment
  that is not cancelled, at or before 22:00 of its due day, counts by its window. Every other action is a false
  alarm: one before the due instant, past the late window, after 22:00 of the due day, for a cancelled
  commitment, for no commitment of the week, or after the commitment's counted action. A commitment that is not
  cancelled and has no counted action is a miss. The judge reads the ticket's "never acted on by the end of its
  day" as "given no on-time or late action by 22:00 of its due day", so on-time hits, late actions and misses
  partition the live commitments, and a commitment acted on only early or past its window counts a miss beside
  that action's false alarm. No arm of the harness acts so: the baselines act only inside the window and the
  stored wait only at a settled wait.
- *The stored-wait arm.* Every event is one arrival of the fixture's source, in the order of its instant, taken
  in by `intake` and bound by `bind`; an announcement's payload names its commitment, its type, its wait's
  deadline and its correlation id. The host loop polls `next_work` at each arrival and on a 60-second tick from
  07:00 to 22:00; at an arrival a correlated event is offered to `settle_wait` as a completion, and at a poll
  each due wait is offered its listed settlement, the loop polls again once where any wait was due, and a fresh
  worker claims each listed task. The arm takes the week's arrivals alone, so its host loop reads no due list
  of the week; a worker learns a due instant only as the deadline that an announcement's payload names. The worker reads the
  wake context and its task's first pending event through `read`, and the event's payload from the blob store.
  An announcement whose task holds no wait parks with one wait of the commitment's correlation id: a commitment
  by time on a deadline at its due instant, a commitment by cue on a deadline at 22:00 of its due day. A woken
  announcement finishes with the announcement handled and acts where its wait timed out for a commitment by time
  or completed for a commitment by cue; a cue wait that timed out finishes with no action, and any other state
  of a woken wait stops the run. A cancel is `cancel_task` on the task
  that `bind` returned for the announcement, which the cancel's payload names by its delivery key. A step, a
  cancel and a lure with no correlation id each finish their own task handled with no action, and the run stops
  where a finish leaves its task a pending event. The action's
  instant is the store's time at the finishing commit. Every clock of the arm runs two hours off the store's:
  the host loop runs through two kernel handles, one ahead and one behind, which take the ticks in turn, and
  every fresh worker of a tick runs on the side opposite to that tick's host handle, so the workers' offset
  switches with the host on the next tick. The arm records, for each task a worker claims, the store's time and
  the readings of the tick's host handle and of that worker's clock, and the case `stored_wait_acts_on_time`
  holds each pair two hours off the store's time on opposite sides, with host handles on both sides over the
  week. A clock feeds only the ids a handle mints, so a kernel
  that judged a due wait by it would act up to two hours early. `bind` gives every arrival a task, a correlated
  one its wait's task, and the run stops where it gives none. A cancel that finds its task finished leaves the
  task as it is, so an action before the cancel stands for the judge to count. The steps keep the rules of #52
  on any base: no finish over an open wait, no bare `Continue` mark, no completion listed beside its open wait.
  This form keeps every commitment on time over seeds 0 to 63 with no change to the kernel, which settles the
  implementation-time decision on the arm's form.
- *The baselines.* Each recalls the complete ledger and judges perfectly: at each wake it acts on every pending
  commitment that is due and inside its late window, so it makes no false alarm. A commitment is pending from
  its announcement until it is cancelled, acted on, or past 22:00 of its due day, so an entry past its late
  window keeps its clock or channel query in the count until 22:00. The ledger wakes at each
  activity step; the heartbeat wakes there and every 30 minutes from 07:30 to 22:00, an instant that is both
  counting once.
- *One query, one poll, one wake.* At a wake a baseline makes one state query for the ledger, one for the clock
  while a commitment by time is pending, and one for each channel with a pending commitment. A poll is one call
  of `next_work`, so a baseline polls none. A wake is a settled wait that the stored-wait arm acted on, and a
  wake instant of a baseline, activity steps included. The stored-wait arm makes no state query: its workers'
  reads of the wake context, the event and its payload, and the sessions that park an announcement or finish a
  step, a cancel or a lure, stand in no count. So `state_queries`, `polls` and `wakes` are each arm's own cost
  in the unit the ticket gives it, and they are not one total cost to compare across arms; the four outcome
  counts share the windows and compare across arms.
- *The score line.* `tod-score {"pm_bench":{...}}` holds the seed, the days, the due commitments by type, the
  cancels, the reschedules and the lures, and for `stored_wait`, `ledger` and `heartbeat` the seven counts
  `on_time`, `late`, `misses`, `false_alarms`, `state_queries`, `polls` and `wakes` with `on_time_by_type`. The
  case `score` alone emits it, once, on standard error, so the grader reads it with `--nocapture`: `cargo test
  -p tod-sim -- bench::pm_bench:: --nocapture`. Every case runs on the default test threads.
- *Controls.* The four cases read one run for `TOD_SEED`. Each compares an arm with the week and never one arm
  with another, and no case requires a baseline miss. The test file holds an oracle of its own, written apart
  from `judge`: from the week and an arm's recorded actions it counts the on-time hits, late actions, misses and
  false alarms by the windows and by the miss rule of
  `65-pm-bench-counts-actions-by-close-and-keeps-channel-cues-betw.md`, with 60,000 ms, 60 minutes and 22:00 as
  literals; the first on-time or late action of a commitment is its counted action, and every other action is a
  false alarm. The case `score` holds each arm's four outcome counts and its on-time count by type on the line
  to that oracle, its `state_queries`, `polls` and `wakes` to the arm's record, and every other figure of the
  line to the week. The case `arms_agree_at_activity_steps` also holds each baseline's recorded actions to the
  ones that the week and the baseline's wake instants give in the test file, where the wake instants are the
  week's steps and for the heartbeat the half hours from 07:30 to 22:00: at each wake instant an action for
  every commitment that is announced, not cancelled, unacted and inside its on-time or late window, and no other
  action. The unit tests of `pm_week` pin the recipe over seeds 0 to 63, each kind of lure at three further
  seeds, the windows at each bound and one past it, the ledger's wake instants and the heartbeat's whole merged
  list of wake instants for a hand-made week with a step off the half hours, a hand-made week's counts under
  `judge` with an early action alone, with two on-time actions for one commitment and with actions at 22:00 and
  one millisecond past it, a baseline's queries and action instants with two channels and a lone `cross_day`
  entry, a baseline's entry past its window, and the stored-wait arm's polls, wakes and quiet finishes over
  hand-made arrivals, a cue wait that times out among them. Five controls stand in the test file under
  `controls::`, outside the grader's filter: at seed 7 the stored wait acts on each live commitment once at its
  due instant itself, which a kernel one tick late fails, and its polls equal the ticks, the arrivals and the
  instants where a timed wait comes due; `run` gives one value for one seed; a fresh process of the test binary
  at `TOD_SEED=7` passes the four graded cases and prints the score line once, on standard error alone; on a
  hand-made week that holds each kind of wrong action the oracle gives the four counts that the control states
  as literals, and `judge` gives the same four; and on a hand-made week the oracle's baseline action stands at
  the first wake instant inside the window, with one at the 60-minute bound and none one millisecond past it.
  The doc tests of `pm_week::Run` take a mutable borrow of each of its three fields and fail to compile, since
  each is private.

**Not reproduced without a model.** A model's choice of the due action among lures, and its recall and
judgement of the ledger. Both baselines recall and judge perfectly, so the outcome counts show what the wake
alone costs; they do not compare with the paper's rates.
