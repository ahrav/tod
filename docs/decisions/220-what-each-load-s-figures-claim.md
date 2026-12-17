# What each load's figures claim
Area: Drills and loads

Each load calls a workload that the package already holds, and a figure stands in its line only where that
workload's own acceptance takes the run's reading. Each driver gains one function that returns the driver's
reading ahead of the bench's acceptance: `burst::reading`, `recovery::reading` and `footprint::reading`. A caller
of one of them judges the reading itself; `load` passes each reading through the bench's own validator,
`burst::line`, `drained_line` or `measured_line`, before a figure prints.

- `load burst` runs the burst driver once, with the bench's workload at seed 0 and its checks, in a run directory
  `burst-0-...` under the load's directory. `burst_intake` is the stored events over the host's time of the
  take-in, in events a second, and `oldest_pending_age` the store's age of the oldest pending event at the
  take-in's end, in seconds, as the burst driver reads it. Both print where `burst::line` takes the reading for
  both measures. The driver calls the kernel's verbs over stores of its own and steps no worker.
- `load recovery` runs the recovery driver unchanged: `recovery::reading` is `recovery::on_disk` with the drain in
  the place of its line. `recovery_throughput` is the drain's items over its timed span, in items a second, and
  `items` its count, 384. Both print where `drained_line` takes the drain. The driver claims its leases through
  the kernel's `claim` over a store of its own.
- `load growth` runs the footprint's run over the fixed mix: `footprint::reading` is `footprint::run` with the
  footprint in the place of its line. `hot_bytes` is the bytes allocated to both stores, `bytes_per_event` those
  bytes over the mix's 100,000 events, and `events` the count taken in. They print where `measured_line` takes
  the footprint, which takes the whole mix alone, so the repository's check, a prefix of 90 events through
  `load::growth`, prints `reading`. The whole mix writes over 300 MB of payload and stays with the stress stage of
  issue #209's eighth pull request.
- `load concurrent` takes the first 300 events of the fixed mix at `footprint::SEED` (`load::ARRIVALS`), each as
  an arrival under the source `intake` with the event's delivery key and payload, the kind `load.concurrent`
  (`load::KIND`) and no subject, task or correlation id, and appends them to the spool of a root that the
  service's set-up made with the empty publish set. It then steps the service's step function,
  `serve::run::Stepper::step`, over the service's ports, which `serve::wire::service_ports` builds, and the
  fixed peer's runner, from which `serve::run::Stepper::new` builds the worker. It steps until 300 steps
  answered a finished run, or until 64 steps in a row made no progress. A step makes progress where the stored
  cursor of `intake` stands at a later position than it stood after the step before, or where the step
  answered a run that finished, `EndCause::Finished`; the load reads the cursor's position ahead of the first
  step and after each step. By the decision panel's ruling on this pull request this rule replaces the count
  by `Stepped::idle`, under which a claim, a start and a run that ended at its deadline each reset the streak,
  so that runs that ended at their deadline again and again over a drained intake stepped on until the restart
  bound of `claim` held every task. A take-in that consumes duplicates alone moves the cursor and is progress;
  a paused take-in is progress while it moves the cursor. 64 (`load::STALL`) is a working figure, which a
  later decision replaces where a reading needs another. A load whose last step answered an unread row,
  `Stepped::Unread`, prints `workload`: the last of its 64 steps in a row with no progress read no store scope
  row. After each step it also reads the oldest pending event of `intake`, whose time is the store's time of
  its take-in, and then the store's clock, and keeps the greatest difference: `oldest_pending_age` is that
  greatest age in seconds, and the summary's own query time stands inside it. `runs` is the count of tasks
  `Done`, and both figures print only where the store holds 300 events, each `Handled`, and 300 tasks, each
  `Done`, and 300 steps answered a finished run, in the order of words that
  `220-the-command-load-its-words-its-statuses-and-its-line.md` gives. The decision panel's ruling
  on this pull request withdraws the reading that the store's counts alone condition the print, and this
  sentence replaces it: after its last step, ahead of the figures and of every removal, the load reads the
  spool's acknowledged position of `intake` and its last position, and where either read fails or the two
  differ it prints `stalled` with no figure and leaves its directory with its stores, as a load that did not
  finish. The kernel commits a chunk ahead of its acknowledgement and keeps the chunk where the acknowledgement
  fails (`171-intake-returns-every-chunk-it-knows-committed.md`), the worker's take-in goes on over that error,
  and a spool handle that met an engine error other than a busy lock answers `Unavailable` to each later call,
  so one such error in the last chunk's acknowledgement leaves the counts whole over a spool whose acknowledged
  position stands behind its last. The check reads the two positions as they stand after the last step: an
  acknowledgement that failed and that a later take-in repeated with success leaves a drained spool, and such a
  load prints its figures. The library function `load::drive` runs the loop with the opened root, the
  service's ports of that root and a runner, so a case replaces one port; `load::concurrent` and the command
  build the ports on the host's clock and entropy with the fixed peer's runner and run the same loop, preparing
  entropy before each step. An age of 0 is no
  value above zero and prints `reading`, and the loop returns that word ahead of the removal of the layout, so
  the load's directory and its stores stay. Ahead of its first append the load refuses with `workload` a root
  whose stored cursor of `intake` stands past `Position::START`, whose spool holds a delivery of `intake` past
  its acknowledgement, or whose store holds an event or a task. By the decision panel's ruling on this pull
  request it reads the cursor first and the spool's two positions second, each a read of one row, and scans
  the events and the tasks only of a root that passes both, so a root that a worker stepped on is refused with
  no scan of its rows. A take-in sets the cursor to the position its read of the spool answers, which for an
  empty spool is the spool's base, so a root on which a service or a load stepped once, over an empty spool
  too, is refused by the cursor's read; before this ruling such a root with no event and no task passed. A root
  that the service's set-up made and that no worker stepped on, paused or not, passes, and the scans read its
  two kinds whole. The case `a_root_that_a_service_ran_on_is_refused_by_the_read_of_its_cursor_ahead_of_each_scan`
  holds the order through a record store that keeps its calls: a root on which the service handled three
  arrivals, a root on which it stepped over an empty spool and a set-up root with one queued delivery are each
  refused with the cursor's read as the store's one call, and a root that passes shows the cursor's read and
  then the scan of the events and the scan of the tasks. The check reads the root once, ahead of the append,
  so the figures count the load's own work where the caller of `load::concurrent` holds the root for the load
  alone until it returns, as `load concurrent` does with the directory it makes. The command opens the record
  store on the host's clock, `load::host_clock`, the system clock, through `load::open_on_host`, which checks
  the directory it is given, makes a run directory whose name starts `concurrent-` in it and calls
  `load::set_up` there; the library function `load::concurrent` takes a root that its caller set up and a
  store clock, so a case pauses the store or moves the clock before it calls. Under the store's pause the step
  function takes the arrivals in and makes no task, and the load ends with `stalled`.

The cases of `concurrent`'s age hold that it is read from the store's clock: under two schedules of a store clock
that stands at one reading and then jumps once, by 9 and by 21.25 seconds, while the first events taken in still
stand pending, the figure equals the jump, and a store clock that stands still gives an age of 0, which prints
`reading`. A third schedule jumps twice, by 9 seconds and then by 12.25 more, while the first events still stand
pending, and the figure is the greatest sample, 21.25 seconds, so a figure kept from the first sample that is
above zero reads 9 there. On the binary's path the store's clock is the greatest of the system's time and the
store's high-water mark. A forward step of the system's time during the run raises the age by up to its size,
and by nothing while the system's time stays below the mark; a backward step holds the clock at its mark, so the
age reads low by up to the step's size; a hold over every sample gives an age of 0, which prints `reading` with
the directory left. No check compares the age with the elapsed time of the run. The case
`runs_that_end_at_their_deadline_over_a_drained_intake_read_stalled_at_the_bound` holds the streak: its runner
moves the store's clock past each run's deadline at the run's start, so each run takes three steps, a claim, a
start and an end at the deadline. The take-in of step 13 is the last that moves the cursor, and the load prints
`stalled` after 64 further steps. The case reads the load's steps from the record store's calls, the read of
the cursor, of the pending summary and of the clock that follow each step, and holds 77 of them, with 26 runs
started and 26 tasks `Running`; a bound of 63 or of 65 gives 76 or 78. Under the count by `Stepped::idle` the
same case starts 2,400 runs, eight for each task. No case holds a take-in of duplicates alone. The cases of the
pause and of a store row that stays unread hold the words `stalled` and `workload`. The cases
`a_scan_that_answers_299_events_or_one_event_pending_prints_no_runs` and
`a_scan_that_answers_299_tasks_or_one_task_running_prints_no_runs` hold the store's counts: over a record store
that answers a scan with one row taken away or with one row in another state, a load whose 300 runs finished
over a drained spool prints `stalled`. The case
`a_root_whose_store_holds_an_event_or_a_task_behind_an_unmoved_cursor_takes_no_append` holds the scans of the
admission: a set-up root with one planted event, or one planted task, is refused at the scan that answers the
row.

Each figure holds for one run of its workload on the host and the disk the command runs on. `concurrent`'s figures
hold for one worker in one process over a spool that holds the 300 arrivals before the first step; its age counts
from each event's take-in by the step function, since the arrivals stand in the spool from before the first step.
The line holds `cost_per_accepted_report`, `event_bytes_mean`, `repeat_rate` and `burst_events` nowhere, since
nothing of this increment measures them. The loads' three estimates, the burst size and a report's cost from a
deployment's own intake wait for a sender and for a count of duplicates from the worker's take-in. The bounds that
issue #209 sets for a host, `oldest_pending_age` at most 120 seconds for `burst` and 300 for `concurrent` and
`recovery_throughput` of 1 or more, are read in the stress stage of its eighth pull request.
