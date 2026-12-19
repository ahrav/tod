# The limits of a stand that ends by time
Area: Kernel verbs

These are the limits of `337-claim-grants-a-task-at-the-restart-bound-behind-a-rest.md` and
`337-a-seeking-pass-reads-on-past-pages-of-resting-tasks.md` at this ticket's head.

- A task whose run ends with no step for its own reason is granted again for good: in the trial's day row such a
  task took 21 grants in its first day and 9 in its second, and once its count stands at 14 or above the clock
  readings of its grants' claims stand at least the ceiling apart, at most 9 such readings a day. Each such grant
  whose run starts holds the worker's one run until that run ends: the run's deadline of `RunLimits` counts store time
  from the pass that started the run, and a running pass checks it at its start on a clock reading that answers, so
  it stops the run at a pass and bounds no slot time. The figures are one
  task's and bound no sum over tasks, and a resting task is listed from its old expiry plus one millisecond, ahead of
  each task created after that time. The share of the worker's run that such tasks take is for the ticket that ends
  them. An end for such a task is no part of this ticket; a run that asks an effect which the host denies is the
  known road, and its end is another ticket's.
- A fault that outlasts both base rests leaves a doubled rest to the wake that makes progress. Measured on the
  measurement branch's rows under a scratch form of this schedule, in idle waits of 30,001 ms of the made clock:
  behind a fault of 32 lease terms a task reaches the repair with the count 10, its first claim comes 18 idle waits
  behind the repair, and where that wake sends its effect and exits, the wake that finishes it comes 41 waits later.
  Only grants raise the count, and with it the rest; a fault's length moves it through the grants it brings. The
  slack is two rests at the base a stand, whoever spends them.
- Each grant behind a rest whose wake commits its checkpoint entry leaves one entry. The spacing of the clock
  readings above bounds the grants, and the entries' commits that follow them can fall closer. In the day row the
  entries of refused submits shared one blob, since their checkpoints' bytes were equal.
- Each grant behind a rest whose wake starts a run is a started run under its task's budget rule, and a hold that a
  dead run placed stays against its scope's cap, as #72 states it. A grant, an entry whose commit applied and a run
  that the runner accepted are three counts. The fixed run of the first deployment makes no model call and no tool
  call and places none.
- A seeking pass whose take-in answers a fault of its intake still claims in that pass; a pass that claims nothing
  there is another ticket's.
- The take-in binds a new event one page of a source's pending events a pass (`take_in` of
  `crates/tod-kernel/src/worker/inbox.rs`), and the event of a task at the bound stays pending. So the read-on ends
  the wait of a batch's later claims below four pages, and the first claim of a batch and a lone arrival still wait
  on the take-in's walk of such events. Derived from the code of `take_in` and no measurement, for k whole pages of
  such events that stand unchanged, a count of pages that the walk cached over them, a lone arrival whose key sorts
  last and one take-in a pass: an arrival that meets the walk at its start, as a batch meets a new worker, binds
  behind k idle passes, one that meets it part way binds behind between k and 2k - 1, and one behind a short last
  page can bind sooner. This ticket leaves the take-in: its change is a ticket of its own behind the pull request of
  #288, which changes that file.
- A pass over resting pages makes the claims that the seek's entry prices at every seeking pass while they rest.
  From a dropped cursor, with every claim of each full page answered `RestartBound`, each claim behind four or more
  full pages waits one idle pass for each four full pages; a kept cursor can add one pass for a task listed ahead of
  it and save one for a task listed behind it.
- What an operator reads: a `restarts` line reports a due task at or above the bound and whether its stand's note
  stands, and says nothing on whether its rest has ended. For a row with a stored expiry whose rest the clock can
  pass, `claim` grants the task again once the clock passes that expiry plus the rest and its other checks and its
  commit pass. The line's bytes are the same at a first rest and at a stand of hours, and no figure of the status
  read tells which rest a task is in. This ticket adds no code for it.
- What no case observes: the service's loop over its on-disk stores under the rule, which the ticket's probe runs
  in a scratch copy and no landed case holds; two workers' commits racing for the grant behind a rest; a renewal
  that lands inside a refusal behind a rest or between a grant's plan and its retry; a failed read of the task over
  a rest's end; a cancelled task at the bound in the rig's fault phase; more than four pages of resting tasks on the
  service; and the day's rows, which are a measurement.
