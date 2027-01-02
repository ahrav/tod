# Runbook

The procedures that an operator follows by hand on a host that runs the service of the package `tod`, or on a host that
sends events to one. One file holds one procedure:

- `a-start-refused-by-the-word-rows.md`: a start or `tod status` is refused because a main file and its log are not of
  one life: `rows` on the record store, or `cover`, `index` or `tail` on a file of any store. Or a line holds
  `behind a frame that fails`, `stands past the last position`, `does not stand as it was written` or
  `find the log's first block as it was written`: read "Three lines end at the copy aside" there.
- The same page, its step 7: the unit reads `ActiveState=failed` while `tod status` ends at status 0 with
  `service status=healthy ... process=gone`. The process has ended, and `health.json` is its last word. Set the names there,
  and read the unit's last lines by `journalctl -r -o cat -u <unit>`. With no refusal among those of the last process, as
  that step tells one, start the unit by it: it has the look at the start limit. At a refusal read "The line of a refusal"
  of its step 5.
- The same page: the health document reads `degraded` with `log_pass_held`, or a line of the running service holds
  `refused the pass at its log's cut length`, also where the document reads `source_refuses_posts`: set the names there,
  and read "A held log" of its step 7.
- `the-replacement-word.md`: `tod status` reads `range=low` or `range=ended`, posts are answered 503 with no byte, the
  health document, not `health.json`, reads `degraded` with `source_refuses_posts`, `tod replace-spool` ends at status 1
  or 3, or it leaves a name `spool-next-<ms>`.
- `a-first-start-that-raises-the-record-store.md`: the unit's program is to change from a build whose `tod version`
  prints `form_level=2` to one that prints `form_level=3`. Or a start or a word of the earlier build ends with
  `the record store's form level 3 is newer than this binary's form level 2`: set the names there and go to its point 6.
- `a-deploy-of-a-new-build.md`: the unit serves a root by one build of `tod` and is to serve the same root by another. Or
  the unit was changed to the new build, and the earlier one is to serve again: set the names there and go to its point 9.
  Or a kill of the service fell into a provider call: read its point 7.
- `a-copy-of-the-data-directory.md`: a whole copy of `<data>` is to be taken.
- `the-senders-records.md`: the compare of what each sender posted with a stopped root. No procedure begins there: its callers are point
  4 of `a-copy-of-the-data-directory.md`, step 6 of `a-start-refused-by-the-word-rows.md`, point 7 of
  `a-first-configured-start-on-a-fresh-root.md` and point 4 of `the-way-back-from-a-configured-root.md`. Begin at yours.
- `the-carry-word.md`: a directory of event files is to reach a deployment's intake, or `tod carry` ends at status 1.
- `a-first-configured-start-on-a-fresh-root.md`: a unit with any of the agent's nine names set is to serve in the place of
  one with none. Or a start ends with a line that holds
  `the root holds intake alone, and a configured service needs a fresh root` or
  `an entry that no start makes, beside an absent data`, or that opens with `tod serve: agent: `: read "The refusal lines"
  there.
  A line that holds `TOD_PROJECTS` on a root that served configured is read by `a-configured-root-gains-projects.md`.
- `a-configured-root-gains-projects.md`: a root that serves configured is to hold its first project or one more. Or a
  start of it ends with a line that holds `TOD_PROJECTS`, also behind `tod serve: agent: `: read "The refusals" there.
- `the-way-back-from-a-configured-root.md`: a deployment that serves from a configured root is to serve from the root
  kept aside again. Or the line of a refused start ends with
  `TOD_SPEND_CAP is unset or differs from the stored triage cap, <cap>`.
- No page holds this state: `tod status` at the operator's endpoint ends with `tod status: the status read failed`,
  and the service ends `unhealthy` with `stores` behind it, for example at a damaged spend row of an idle scope. Say no
  further `tod status` beside the service, since each can end it again. Stop, and hand over that line with the unit's last.
- `a-first-configured-start-on-a-fresh-root.md`, its point 10: `tod status` prints `alert kind=unheld subject=<task id>`, or
  the health document, not `health.json`, reads `degraded` with `operations_unheld`. Read it ahead of any `tod cancel`.
  Where the line reads `reason=payload_missing` and `recorded=yes`, the payload of the event behind `event=` was found gone
  earlier, and this read found it gone still or could not verify it. With `recorded=no` this read found it gone beside such a
  line of the same task. No session of that task starts, and point 10 does not hold the state. First let
  the sender post that delivery again with the same bytes, by a path that still leads to the same source: other bytes under its
  key, or another source, mend nothing. `event=` is the kernel's own id and stands in no request, and no command names the
  delivery behind it. Find it in the sender's records, and post nothing on a guess. The line leaves at the take-in, and the
  task goes on once each payload that it lost is back: have the delivery of each line posted. A line with `recorded=no` also
  leaves with the last `recorded=yes` line of its task, its payload still gone, and comes back as `recorded=yes` at the task's
  next grant. The repeat puts the payload back only where it is absent, in the event's own
  compartment. Say `tod status` once more over a line that stays: where it stays again, the payload can be there and fail each
  read, and no repeat mends that. Where the sender cannot post, `tod cancel` ends the task and the line. Where that word answers
  `the task is done`, the line stays until the payload is back, and nothing waits for it.
- `a-first-configured-start-on-a-fresh-root.md`, its point 10: a line of the running service holds `does not decode and is
  passed by`, the health document, not `health.json`, holds the member `undecoded`, or `tod check` prints a line
  `check task=<id> undecoded` or one that holds `class=task`. Read it ahead of any `tod cancel`.
- No page holds this state: the health document, not `health.json`, reads `degraded` with `store_clock_ahead`,
  `store_clock_unreadable` or `pass_standing`, or a line of a start opens with `tod serve: the store's time stands `. Take no
  silence of this root for a good one while one of these words stands (read in the code, not played).
  - At `store_clock_ahead`, and at the line, no source turns stale and no work grows old. Read `store_ahead_ms`, by which the store's
    time stands ahead of the host's clock. Hold that clock against a second clock ahead of any change of it. Where it is behind, have
    it set right, and where the two agree, change nothing: the word ends at a post with 10,000 ms or less left. Behind that end a
    source that broke under the lead can still read as a sound one. No time alone ends that: it takes about 70 s where the host's clock
    runs on and the passes go on, and longer where that clock steps back again. Write down the `at_ms` under the word, and take the
    silence for a good one at a document whose `at_ms` stands more than 60,000 above it and whose sources read no `stale`.
  - At `store_clock_unreadable` look at the store: read the unit's last lines by `journalctl -r -o cat -u <unit>`, and where the word
    stays, hand them over with the document.
  - `pass_standing` says that no new document came for more than 90 s, and not that a pass is at fault: a sound pass that copies a log or
    waits for a slow disk reads it too. Read `pid` and `passes` twice, 60 s apart. At another `pid` begin anew, and where `passes` rose,
    the loop runs. Where both stand, a new start needs a second sign: the unit's lines gained none between the two reads, by
    `journalctl -r -o cat -u <unit>`, and nothing shows a slow copy or a checkpoint. Look for these, which a new start does not mend:
    - `<data>/records/store.db-wal` stands at 256 MiB or a little above: an outside reader can hold that log. Start nothing anew, since a
      start beside that reader is refused, and read "In the measured size-limit case" of `the-replacement-word.md`.
    - The service was started behind a kill or a stop, and its first new delivery came since: it can be copying a long log. Read the
      entry `healthy` of step 7 of `a-start-refused-by-the-word-rows.md`, since a new start begins that copy anew.
    - `grep State: /proc/<pid>/task/*/status` prints a `D`: a thread waits inside the kernel, most often for the disk, as in a long sync.

    Where one of these shows, or the second sign is absent, wait and read again. Where both signs stand, look at the unit by its last
    lines, and start it anew by steps 1 and 7 of that page.
- `a-scope-at-its-cap.md`: `tod status` prints the line `alert kind=budget`, while the service's health document reads
  `healthy`: a call of that scope was denied. Where the service writes no report, ask `tod status`, beside a running
  service at the operator's endpoint: the lines `spend` show each scope's settled sum, reserved sum and cap. Or the line
  of a refused start holds `in TOD_PROJECTS differs from the stored cap, <share>`, where that share is to change or a cap
  word was said on this root. Behind a cap word the lines
  `TOD_SPEND_CAP is unset or differs from the stored triage cap, <cap>` and
  `the shares sum to more than TOD_SPEND_CAP` lead there too, and no way back is owed. Each of the three goes ahead of the
  entries above. The page reads the stored caps ahead of any setting.

A procedure holds, in this order: its state as an operator sees it, with the status and the line; one command that
sets `data`, the name that every later command uses (`events` in `the-carry-word.md`, which works on no root; for
`the-senders-records.md` its caller sets `checked`); the
steps, each with its command, its good end and what its other
ends mean; a cleanup, where the steps leave paths behind; and "What was measured". A place such as
`HostFns::read_pairs`, `crates/tod/src/serve/host.rs` names the code that a sentence was read in.

- `<unit>` is the name of the service's unit under `systemd`, whose main process is the service itself. A unit of a
  user's manager takes `--user` behind `systemctl` and `journalctl`.
- `<root>` is the directory that the unit starts the service in: `systemctl show -p WorkingDirectory <unit>` prints it
  behind `WorkingDirectory=`. `<data>` is `<root>/var/tod/data`, and the usage lines of `tod` call it `<root>`. Where the
  command prints anything but one absolute path, such as nothing or `~`, take `<data>` from a line of this unit that
  names a file below it. With no such line, stop.
- *Status* is the exit status of a command, which `echo $?` prints directly behind it.
- Run every command on the root as the user that the service runs as: a start, `tod status` and `tod replace-spool`
  refuse a data directory of another user (`kept`, `crates/tod/src/serve/setup.rs`). Run the `tod` that the unit starts.
- *The read of the holders* is `fuser -v` on the paths that a step names. Run it with root's rights. Without them it can
  pass by a process of another user, and by the service for the service's own user too: beside a running service it named
  no process at `<data>` and none at the paths of step 1 of `the-replacement-word.md`, and in the read of step 3 of
  `a-start-refused-by-the-word-rows.md` it named the service at the three `-shm` files alone (measured). So without
  root's rights status 1 with no line is no proof that no process holds the root. Read the unit's main process then by
  `systemctl show -p MainPID <unit>`, as step 1 of that file does, and by `lslocks -p <pid>`, whose rows of the kind
  `FLOCK` show its locks with an empty path (measured).

  Each row of `fuser -v` names a process that has the path open, with two exceptions. A `c` under `ACCESS` marks a
  process whose current directory is that path, such as your own shell: leave the directory, and read again. A row with
  `kernel` under `PID` and `mount` under `ACCESS` names a mount point and no process. A line that a name ending in `-wal`
  does not exist is no fault where a listing shows no entry of that name: that log is absent. `fuser` follows a link and
  prints the same line for a link with no target.
- *End* a process that a read names at or below a data directory, or at `<root>/var/tod` alone, where the lock of a start stands.
  The unit's main process ends by the stop of step 1 of `a-start-refused-by-the-word-rows.md` alone. Each other one, but a service that
  a hand started, ends by `kill -KILL <pid>` alone: at every file, on a stopped root and beside a running service. Root's rights change
  what the read names, and not the signal. Do not let the program quit, and send it no plain `kill <pid>`: its own last close can take
  a log away with no sync of the main file, and a later loss of power or an earlier failed write of that file can then lose answered
  payloads (decision file 677, "The limits"). KILL leaves the log and costs a reader nothing. A mount point is a stop by the step alone.
  - *Ahead of the signal,* since an id can pass to another process: right behind the read write down the id with the line that
    `ps -o lstart=,args= -p <pid>` prints, the start and the command line. Whoever sends the signal says that `ps` again directly ahead of
    it. At another line, one with another start among them, or at none send nothing, and take the read again: an id that it names no more has
    ended only at the good end of the last point. A short time stays open between that `ps` and the signal. Where `kill` prints an error, stop.
  - *A `tod serve` that a hand started* (step 7 there), told by its command line, ends by a plain `kill <pid>` behind the same `ps`: a
    KILL inside a provider call can charge a whole reservation, and the service's own close syncs the main file or leaves the log
    (decision file 682). It waits for a call, up to 47 s: send nothing more in that time. On a configured root with a front take "The
    pause" and "The sign" of point 2 of `a-deploy-of-a-new-build.md` first. With no front say no pause (not played).
  - *Another person's program:* stop, since its owner ends it, by this rule too. The read changed nothing on the root.
    Write its process id and the line of that `ps` into the deployment's record, ask whose it is, and hand this rule over with it.
  - *Behind the signal,* the KILL or the plain `kill <pid>`, say two reads in this order: the read again, and
    `grep -E '^(State|Threads):' /proc/<pid>/status`, the process's state and the count of its threads. Good end: the read has no fault and
    names the process no more, and that `grep` prints both `State:` with `Z` and `Threads:` with 1, an ended process whose parent has not
    read its end, or neither and `No such file or directory`, where `kill -0 <pid>`, which sends no signal, then prints
    `No such process`: a `/proc` that hides a live process has no such file too. At `Z` and a count above 1 its first thread has ended,
    another one may still write, and the read can pass it by (played ahead of a KILL, with and without root's rights). At any other print,
    one of the two lines alone among them, say all of it again in this order, with no new signal, for a `tod serve` once 47 s have passed
    since its signal. Stop where the good end is not met then either.

  Two programs stand outside this rule, since neither has a store's file open. The flush session of step 3 of
  `a-start-refused-by-the-word-rows.md` ends by its `quit`. A pass of `the-carry-word.md` that you started ends by `kill <pid>`. A mark
  *played* or *measured* of an end is of the rule at its play: a plain `kill <pid>`, but for a compartment's file on a stopped root.
- *Stop* means: where a start of these steps was refused, or its process ended, first stop the unit by step 1 of
  `a-start-refused-by-the-word-rows.md`, since a restart policy can start it again. Then run no further command, start
  nothing, remove nothing, and hand the command, its status and its lines to whoever owns the deployment. Where the text
  names a cure for an end, do the cure and run the same command again in place of the stop.
- `old_work`, `pending_after_ms` and `oldest_pending_age_ms` are members of each source of the health document, the answer
  of `GET /v1/health` (`Source`, `crates/tod/src/serve/health.rs`). The document's `status` does not follow them
  (measured; the row "Old work in the health document" of `the-replacement-word.md`). Of the three `tod status` prints the
  last alone, on the line that opens with `source=`, and that is the typed read. With no front named, as
  `env -u TOD_FRONT_FOR tod status "${data:?}"` has it (check 3 of step 5 of `a-start-refused-by-the-word-rows.md`), it
  needs a stopped root: beside a running service that form ends at status 3 with no such line. A document that reads `healthy`,
  `task_undecoded` or `operations_unheld` reads `degraded` with `pass_standing` once its post is over 90 s old, and up to then it can
  keep its word while it is old. No other word has a bound on its age. Two reads of `passes` at one `pid`, apart by more than a pass
  takes, tell whether the loop runs: `host_ms` against the clock tells it only where the host's clock has not stepped. No line of these pages
  and no code gives a command that reads the document.
