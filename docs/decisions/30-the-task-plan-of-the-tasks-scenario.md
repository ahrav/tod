# The task plan of the tasks scenario
Area: Simulation rig

`plan_tasks::TaskPlan::new` computes the plan before the first step from the run's params stream, within the
sizes of a case's `Shape`, and holds the expected work in the core's form, which the end conditions read.

- The fixture holds one source, `alpha`, with a staleness bound of 60 seconds, the two destinations `mail` and
  `tracker`, and one subject for each finding-serving task.
- Two to three slots, as the shape gives, and one to four tasks with at most eight rows, three at most in a task.
  A task holds two effect rows at most, one at each destination, so no two of its rows share a destination.
- Each finding-serving task serves a finding of its own: its first row's arrival names the subject of the
  task's ordinal among them. Two tasks that served one finding would share one operation by the contract, and
  `end_work` finds a row's operation by its task and destination (the ruling of ticket 24's probe).
- Where the shape asks for it, the plan holds one pair of goal-serving tasks of one compartment: two first-row
  arrivals that name no subject, each task with one effect row at `mail`. A goal-serving task's operation id
  takes the task's id, so the pair runs that rule, and its witness is both tasks `Done`, each with its own
  operation. The pair stays outside the cancel set.
- Each row has its own arrival, with delivery key `t<task>r<row>`. A first row's arrival names the task's
  finding, or no subject; a later row's names its task and is pushed once the task is stored.
- The cancel set is the first finding-serving task where the shape asks for one, and that task holds effect
  rows alone, so its cancel point (`sends` holds an operation of the task) can be reached.
- The closing verb for a cancelled task's operations is `record_receipt` in odd cohorts and `reconcile` in even
  ones, so both occur within the seeds of episode 4; a drawn verb could leave one of the two unseen there.
- The sizes keep the liveness bound at or under 600 port calls: four tasks and eight rows give at most twice
  (4 x 8 + 8 x 31), 560.
