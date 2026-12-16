# What each load's figures claim
Area: Drills and loads

Each load calls a workload that the package already holds, and a figure stands in its line only where that
workload's own acceptance takes the run's reading. Each driver gains one function that returns the reading the
bench would print: `burst::reading`, `recovery::reading` and `footprint::reading`.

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
  `serve::run::Stepper::step`, over the service's ports with the fixed peer's runner, built by
  `serve::wire::service_ports` and `serve::wire::worker`. It steps until 300 steps answered a finished run, or
  until 64 steps in a row answered idle by `Stepped::idle`: a paused take-in that stored nothing, an unread row,
  an idle or a quiet pass. 64 (`load::STALL`) is a working figure, which a later decision replaces where a
  reading needs another. After each step it reads the store's clock and the oldest pending event of `intake`,
  whose time is the store's time of its take-in, and keeps the greatest difference: `oldest_pending_age` is that
  greatest age in seconds. `runs` is the count of tasks `Done`, and both figures print only where the store holds
  300 events, each `Handled`, and 300 tasks, each `Done`; otherwise the word is `stalled`. An age of 0 is no
  value above zero and prints `reading`. The command opens the record store on the host's clock,
  `load::host_clock`, the system clock, through `load::open_on_host`, which makes the run directory `concurrent`
  in the load's directory and calls `load::set_up` there; the library function `load::concurrent` takes a
  root that its caller set up and a store clock, so a case pauses the store or moves the clock before it calls.
  Under the store's pause the step function takes the arrivals in and makes no task, and the load ends with
  `stalled`.

The cases of `concurrent`'s age hold that it is read from the store's clock: under two schedules of a store clock
that stands at one reading and then jumps once, by 9 and by 21.25 seconds, while the first events taken in still
stand pending, the figure equals the jump, and a store clock that stands still gives an age of 0, which prints
`reading`. Those schedules hold no second jump, so they hold the store's clock as the age's source and leave the
maximum over the passes to the code and this entry.

Each figure holds for one run of its workload on the host and the disk the command runs on. `concurrent`'s figures
hold for one worker in one process over a spool that holds the 300 arrivals before the first step; its age counts
from each event's take-in by the step function, since the arrivals stand in the spool from before the first step.
The line holds `cost_per_accepted_report`, `event_bytes_mean`, `repeat_rate` and `burst_events` nowhere, since
nothing of this increment measures them. The loads' three estimates, the burst size and a report's cost from a
deployment's own intake wait for a sender and for a count of duplicates from the worker's take-in. The bounds that
issue #209 sets for a host, `oldest_pending_age` at most 120 seconds for `burst` and 300 for `concurrent` and
`recovery_throughput` of 1 or more, are read in the stress stage of its eighth pull request.
