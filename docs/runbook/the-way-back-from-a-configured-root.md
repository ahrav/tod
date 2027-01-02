# The way back from a configured root

## The state

The deployment serves from a configured root and is to serve again from the root that it kept aside. *The entry* is
`docs/decisions/550-a-service-configured-for-the-agent-holds-two-sources-and-ano.md`. A service is *unconfigured* where
none of the agent's eleven names is set in its environment, and *configured* where the entry's nine are, as far as they
are needed. The table "The nine names" of
`docs/decisions/550-the-agent-s-names-the-construction-site-and-its-working-figu.md` lists those. The other two are
`TOD_PROJECTS` and `TOD_AGENT_SHOW`. *The new unit* serves
`<new>`, configured. *The standing unit* is the unit of the root kept aside, `<root>`, and it is stopped.

Or a start ended at status 1 with this line (`capped`, `crates/tod/src/serve/wire.rs`), where `<cap>` is the stored cap
in billionths of a dollar and `<data>` is that of `<new>`. Then set the names and go to the end of point 1, which reads
it. Where `unread` stands in the place of the cap, take step 1 on the unit that made the start, and stop.

    tod serve: stores: <data>/records: TOD_SPEND_CAP is unset or differs from the stored triage cap, <cap>

`README.md` says how to read `<root>`, `<data>`, `<unit>`, *status* and *stop*. *The first procedure* is
`a-start-refused-by-the-word-rows.md`, and *step N* a step of it. *The copy page* is `a-copy-of-the-data-directory.md`.
*The document* is the answer of `GET /v1/health`. Run on each root the `tod` that its own unit starts, since the two can
be two builds. Points 2 and 3 read the drain by the line `spool source=triage`. A `tod status` on `<new>` that ends at
status 0 without it reads no drain. Where the deployment's record shows a build ahead of issue 729's change, go by
*the earlier page* with each unit's own `tod`: `git show 57c76377594e:docs/runbook/the-way-back-from-a-configured-root.md`
in a clone of this repository. Else stop: beside a damaged scope of `triage` the word prints none either (read in the code).
A `tod` of a build ahead of issue 587's change does not refuse a root whose spool's log is in the state
that point 1 names, where the spool alone holds the append: at act 4 behind the compare it empties that log, and
`unread=0` can then read as the good end over an answered append that it left out
(`docs/decisions/587-the-spool-s-open-refuses-a-log-with-an-answered-append-behin.md`; read in the code at
`1fd9b06ac0a4` and in that entry, not played). A `tod` of a build ahead of issue 577's change does not refuse a root
whose record store's log holds a later commit behind a frame that fails: it serves the root without the commits behind
that frame and empties that log at its first word, and this page did not read what the word of act 4 behind the compare
prints on such a root (`docs/decisions/577-an-open-of-the-record-store-refuses-a-log-with-later-commits.md`; read in the
code at `b33dc966758e` and in that entry, not played).

`systemctl show -p WorkingDirectory <unit>` prints `<root>` for the standing unit and another directory, `<new>`, for the
new unit. At anything else, stop. Step 1's last command on the standing unit prints `MainPID=0` with
`ActiveState=inactive` or `ActiveState=failed`. At `ActiveState=activating` something starts it: hold that off, and take
step 1 on it. At any other reading, such as `ActiveState=active`, stop, and leave that unit as it runs: nobody has read
what it holds or who sends to it. Beside a running service, and behind a kill, `health.json.next` stands next to
`health.json` and is no fault. Write down the `started_at_ms` of `<root>/var/tod/health.json`, which act 1 behind the
compare reads again. Read it as a user that can, with no hand-back of `<root>`. Where nobody can, stop.

Then read the following in the deployment's record, ahead of act 1 of point 2, while the new unit still serves. Stop
where one is not so or the record does not say: nothing is changed yet. But for the compare and the send of chosen bodies
no landed line gives a command for any of them.

- *The names.* The standing unit has none of the nine names set and neither `TOD_PROJECTS` nor `TOD_AGENT_SHOW`, since a
  start with one of the two and none of the nine is refused
  (`docs/decisions/605-a-project-is-a-scope-and-a-source-cursor-below-the-triage-ro.md`).
  The new unit has its names, with `TOD_SPEND_CAP` as the cap that the root stores: `cap_billionths=` on the line
  `spend source=triage` of `tod status`.
- *The pause.* The configured root is not paused. A paused service claims no task, so point 2 would not end. Whoever set
  the pause decides on its end.
- *What a session can read,* in these lines *the reach read.* Point 2 starts sessions. Read first which build the new unit
  starts: the deployment's record names the commit of its `tod` beside that file's sum. At a commit with issue 822's
  change a session reads of the host what the list of
  `docs/decisions/822-a-session-s-unit-begins-from-an-empty-root-and-shows-a-close.md` shows, and of every root the files
  of its own session alone. Compare the resolved path of `<root>`, and of each copy, with the resolved path of each
  source of that list: `/usr`, `/bin`, `/sbin`, `/lib`, `/lib64`, `/etc/ld.so.cache`, the program, the `tod` itself and
  each path of `TOD_AGENT_SHOW`. The record shows that neither `<root>` nor a copy is one of them, stands below one or is
  mounted a second time below one. That is the whole read.

  At a commit ahead of it a session's unit hides
  `<new>/var/tod/data` and no copy beside it (`Launcher::new`, `crates/tod/src/serve/launch.rs`), and a session can read
  "every other file that the service's user can read"
  (`docs/decisions/551-a-triage-session-is-handed-the-prompt-and-three-typed-values.md`). The homes that the unit hides
  are `/home`, `/root` and `/run/user` (`HOMES`, `crates/tod-sandbox-unit/src/unit.rs`), judged by the resolved path. A
  service user's home at another path, such as `/var/lib/tod`, is open to a session. The record shows:
  - `<root>`, and each copy that stands away from `<new>`, is below one of the three, or the service's user can read no
    file of it.
  - Of each copy beside the data directory of `<new>` the service's user can read no file. No home covers such a copy,
    since a root below a home starts no session
    (`docs/decisions/551-the-agent-s-directories-are-fixed-names-under-the-judged-roo.md`).

  Another owner is enough only where no mode and no group lets the service's user read the files. Mode 0700 under that
  user hides nothing from it. Take this read again ahead of every start of the new unit with no pause, for `<root>` as it
  then stands and for each copy made since. Where one is not so or the record does not say, make no such start, and stop.

  Act 4 of point 2 lays one more copy beside that `data`, under the service's user, and a second pass lays another. Ask
  now what puts those out of a session's reach. Where the record names nothing, go on, and tell whoever owns the
  deployment that a count above 0 in point 3 then ends this page with the root paused.
- *The root kept aside.* A start refuses `var`, `var/tod`, a `var/tod/client` that stands and the parts of the data
  directory where another user than its own holds them (`make_owned_dir`, `crates/tod/src/stores.rs`; `kept`,
  `crates/tod/src/serve/setup.rs`), and its user has to reach `<root>` itself. Where the standing unit's user lacks one
  of these, the record says what hands it back. Point 4 does so, and not before. The root was left drained and with no
  pause: where the record does not say this one thing, go on, since act 4 behind the compare reads it.
  The start sets a `var/tod/client` of its own user that this user cannot enter to mode 0700, and refuses one with any right
  for the group or for others.
- *The programs and the room.* The absolute path of the `tod` that each unit starts, since the copy page and act 4 behind
  the compare run it. Without root's rights, also each program that can reach the data directory of `<new>`, what holds off
  whatever starts it, and who reads its process id at the stop: point 1 of the copy page ends a running one by *End*, and
  by no quit of its own. Once the names are set, take the reads of that point ahead of a stop, and see that `xfs_io` knows
  `syncfs` (step 3). On a volume that shares no blocks the room is for two copies, since point 3 can lead to a second.
  Point 2 takes these reads again behind the stop.
- *A boot.* What keeps the standing unit off and what lifts that, and what keeps the new unit off from act 4 of point 2
  on, with a start of point 2 still possible.
- *The compare and the senders.* Who makes the compare of point 4, and how. What stops each sender, what sends chosen
  bodies alone, and what holds the others back. From act 1 of point 2 the senders stay stopped through the compare.
  The standing unit stays stopped. The new unit serves during the drain; it can still answer 202.

## Set the names

For `<new>`, by the command of the first procedure:

    data=$(realpath -e "<new>/var/tod/data") && at=$(date -u +%Y%m%dT%H%M%SZ) && test -d "$data/records" && echo "$data $at"

Good end: status 0 with one line, the path and the time. Write both down. "Set the names" of the first procedure says
what to do at any other end and in a new shell.

**Where the host restarted,** no state of a unit that you read before it counts (not played). Stop where you cannot tell
which unit is to serve. A boot sets no `from`: where step 7 asks for the lines of a start, set it to the boot's time.

- *Ahead of act 1 of point 2:* begin again at "The state". On the way "The configured root serves on" of point 1, take
  that way again from its first read, and take step 1 on the new unit only where one of its reads fails.
- *From act 1 of point 2 to the start of the standing unit (act 5 behind the compare):* take step 1 on both units. Where
  act 5 had lifted what keeps the standing unit off at a boot, lay it again as the record names it. Then stop.
- *Behind that start:* take step 1 on the new unit alone, and read `started_at_ms` in `<new>/var/tod/health.json`, by
  that path, since `data` names `<root>` by then. At another value than the one that you wrote down last in point 3, that
  unit was started and can have answered 202 for bodies that stand in no compare. Leave its root paused, stop each sender
  that act 6 or 7 let run, send none of those bodies, and hand over that a compare of both roots is owed again. The
  standing unit serves on. The old value shows only that no start came as far as that file, and `MainPID=0` shows nothing
  of it. Then read the standing unit by the two reads of step 7 and their ends: where it has not started healthy, stop.

## 1. The root that serves, and the order

The root kept aside is the one that serves: "An unconfigured start still serves the root kept aside." (the entry). No
word moves an event from one root to another.

**Make no start with no configuration on `<new>`,** and no word and no start of an earlier build, ahead of the good ends
of the copy and its read back (point 2). Where you cannot hold that order, never make that start. No step of this page
needs it.

- *What the start does.* It ends at status 1 with the line of "The state", and it changed `spool/spool.db-shm` (played).
  Since issue 623's change it keeps each log that holds bytes, but the record store's where a layout step is pending
  (`docs/decisions/623-a-refused-start-or-word-keeps-each-store-s-main-file-and-log.md`). Where the log of the record store
  or of the spool still holds bytes, a build ahead of that change empties that log too (`validate`,
  `crates/tod-store-sqlite/src/lib.rs`; `empty_log`, `crates/tod-intake-spool/src/lib.rs`; read in the code). A spool's
  log in which the open tells an answered append behind a frame that fails is not emptied, and neither is a log of the
  record store in which a later commit stands behind such a frame: the start then ends at status 1, in the place of the
  line of "The state", with the first line below for the record store and with the second for the spool (with the line on
  the stored cursor where that check, which comes first, refuses), and the way on is the first procedure's paragraph on
  the lines that end at the copy aside
  (`docs/decisions/577-an-open-of-the-record-store-refuses-a-log-with-later-commits.md`; `inspect`,
  `crates/tod-store-sqlite/src/lib.rs`;
  `docs/decisions/587-the-spool-s-open-refuses-a-log-with-an-answered-append-behin.md`; `compare`,
  `crates/tod-intake-spool/src/lib.rs`; `judge_with`, `crates/tod/src/serve/setup.rs`; read in the code at
  `bafeda5c614d`).

      tod serve: stores: <data>: the record store's adapter refused the store: whole commits stand in the store's log behind a frame that fails; copy the data directory aside with the service stopped and run no word on this root
      tod serve: spool: <data>/spool: whole commits stand in the spool's log behind a frame that fails; copy the data directory aside with the service stopped and run no word on this root

  A read back against a copy taken ahead of that start then ends at status 1; for a start that kept a log this page read
  no line that shows it, and the act is the same: stop, and keep the copy. For a start that ran between the copy and the
  read back, point 3 of the copy page says: stop, and keep the copy.
- *What it leaves.* `health.json` reads `unhealthy` with the reason `stores`, and the next `tod status` prints
  `service status=unhealthy reason=stores ...` at status 0 on a root whose stores are sound (played, 26 of 26). In a
  unit with a restart policy `systemctl start` ended at status 0, the journal held the line five times and the unit
  ended `failed` (played, two rows).
- *An earlier build.* Its start and its `tod status` refuse a configured root too (the entry). The word of a build of
  `113fb88ee126`, a commit ahead of the configured service, ended at status 1 with the line below on each of three
  configured roots, and it changed six files of the spool and the record store. The word of `c68eefe9b67e`, the build
  whose service had made the roots, then ended at status 0 with the same `pending` (measured). No start of the earlier
  build was run. A kill had left those roots: on a root at rest such a word changes the spool's index alone. An earlier
  build with an agent configuration serves a root with no project that a later build served. One whose document knows no
  `reason` `operations_unheld` reads `healthy` over an operation that cannot be sent. A root behind `tod spend` starts on
  such a build of form level 3 too, and counts from the carried figure (played once, on a root with two projects; the other three
  not played). A build ahead of `tod spend` has no word for a cap, and one ahead of issue 665's change prints no `spend` line. So read the
  stored cap ahead of the way back by the later build's `tod status`, or from the line of a start that the cap refuses.

      tod status: the stores did not open: stores: <data>/records: the store holds another count of source cursors than one

**Where the line of "The state" brought you here,** take step 1 on the unit that made the start. A start by hand has no
unit: see that its process has ended and that nothing starts it again. The start ran with names or a cap that are not as
the record has them. No landed line sets a unit's names, so hand the line over to whoever owns the deployment, who
decides which root is to serve. Where the record names another cap for this root than the printed `<cap>`, row 3 of "The
refusal lines" of `a-first-configured-start-on-a-fresh-root.md` moves the stored one, on the stopped unit.
Then, once the new unit's names and its cap are as the record has them:

- *The configured root serves on* (not played): see that the standing unit is stopped, as "The state" reads it. Take the
  reach read, and stop where one of its lines is not so or the record does not say. Then take step 7 on the new unit,
  until it has started healthy. This page ends there. The standing unit stays stopped, and nothing is sent again.
- *The way back:* the reads of "The state", and then point 2. A start that was refused ahead of any copy does not bar
  the copy of point 2 (not played).

At the same line again, at either start, stop.

## 2. The senders stopped, the drain and the copy

Take this point ahead of any resend. A sender that has read no answer, or whose bundle seems to hang, sends nothing
again before point 4.

1. Stop the senders. No landed line stops a sender: the deployment's record names each one and what stops it. Where it
   does not, stop.
2. Start the new unit once more, by step 7, behind the reach read. Where it already runs, leave it running. Take step 7's
   two health and `MainPID` readings a minute apart. For the journal, use step 2's command with that `MainPID`:
   `journalctl -o short-iso -u <unit> _PID=<pid>`, in place of the command that needs `from`. Read this process's lines in the current
   boot: require its start line and no refusal, where a line that step 7 names as one of a running service is none. If the
   readings do not identify one healthy process or its journal is missing or ambiguous, stop. Whether you started it or
   it ran, write down the `started_at_ms` of `health.json`, by step 7's second command: later acts compare it.
3. Wait for the drain. One print of the running service's word, `tod status "$data"`, tells it at status 0:

   - `pending=0` on the line that opens with `source=triage`, and on each project's, which opens with `source=p-` and 24
     hexadecimal digits, the project's label. Do not wait for the `pending` of `source=intake`: a configured service
     binds no task to its events, so it does not fall.
   - `unread=0` on each line that opens with `spool source=`: that of `intake`, that of `triage`, and each project's,
     which holds its label and ends with `project=<owner>/<name>`.

   At a line that opens with `service status=` the unit has ended, and the word read the stopped root: take act 2 again,
   whatever the counts read. At status 0 with no line `spool source=triage` go on as "The state" says. Else a count above
   0 or printed as `-`, a line that you cannot read, or a status other than 0 means not drained: say the word again,
   until the longest wait ends. Beside a running service the word reaches the operator's
   endpoint only where `TOD_FRONT_FOR`, `TOD_FRONT` and `TOD_FRONT_REGION` name this root's front, by the deployment's
   record. Else it ends at status 3 with `another process holds the root, and no front is named for it`: nothing was
   read. While another process holds the record store it can end at status 1, `tod status: an alert's record failed`:
   that tells of a held store and of no stopped service (an outside play at `ea7c52eec9b6`).

   The document is no such read: it is of the loop's last pass. In a provider call it stands one
   call behind, at most a call's bound, and a delivery answered meanwhile reads `unread` 0. Under a held store it stands
   up to one pass behind, about 20 s in that play, while the word's spool line tells the delivery at once.
4. Take points 1 to 3 of the copy page, with `<new>` and the new unit in the place of its `<root>` and `<unit>`. Its
   point 1 stops the new unit by step 1: from there on keep that unit off at a boot too, as the record names it.
   - Status 0 of its closing word, with `paused=no` on the line that opens with `status at_ms=`: go on with point 3 of
     this page, in the place of the start that the copy page names there.
   - Status 0 with `paused=yes`: stop. Where it is the pause of a deploy that still stands, told by the `paused_at_ms` that
     point 2 of `a-deploy-of-a-new-build.md` wrote down, hand back to whoever runs that deploy. Else leave its end to whoever
     set it.
   - Its lines ask for a start: the one ahead of a new copy, or step 7 of the first procedure behind a line that holds
     `are not of one life`. Either runs with no pause. Take the reach read ahead of it, for the copy of this act and for
     the copy aside of step 3 too, and stop where it does not hold or the record does not say (not played).
   - Its lines lead to step 6 of the first procedure: stop ahead of it. A laid copy lacks the tasks done since it was
     taken, so the compare would send their bodies a second time. Of a laying outside this page, behind a start that was
     killed, two things hold (read in the code at `590c737b3bba`):
     - The health file stands outside what the laying moves. So behind a laying and ahead of the next start `tod status`
       ends at status 0 and prints the service status that the killed start wrote, `starting` or `healthy`, with no
       service running: read the unit's state for whether a service runs. The next start writes the file anew (`beside`,
       `crates/tod/src/serve/health.rs`).
     - Projects that the killed start had committed are gone with the moved directory and stay in it. No start and no
       word on the laid root says that they stood, so the record of the laying names them (`gain` and `listed`,
       `crates/tod/src/serve/projects.rs`).

No measured row bounds the wait of act 3: set a longest wait ahead of act 2. At its end go on with act 4, whatever the
word reads and also where no front is named, with the senders still stopped (not played). Point 3 is the typed read.
Where a bundle is left it takes the drain once more, if the record shows the copy of act 4 out of a session's reach, and
else it ends the page with the root paused. A stop that comes too early can cost a further session of each undone bundle.
In one outside play it cost a project's share 17,551 billionths, where the other project's bundle cost 82.

Played, on a root stopped while one session hung:

- *Sent at once,* the bundle whose session was charged had a task on both roots, 1 of 1 in each of two plays.
- *Held, and drained by the second start,* 9 of 9 bundles were done on the configured root, with 0 second tasks and 0
  acknowledged ids with a task on neither root, in two plays. The price was a second session of the bundle that hung.

Played, two rows: a process killed with a session at work was started again by the manager and drained the same way.

## 3. The typed read behind the stop

One `tod status` on the stopped root tells whether it is drained. A delivery that waits in the spool is in the `unread`
of its source's `spool` line, and one that was taken in and is not done is in the `pending` of its source line
(`docs/decisions/729-tod-status-prints-the-spool-line-of-the-source-triage.md`). Two words in this order are the read:

1. `env -u TOD_FRONT_FOR tod pause "$data"` on the stopped root. Good end: status 0 with `paused=yes`. Write down the
   `paused_at_ms` of that line. A second `tod pause` leaves it as it is, and one behind a `tod resume` sets it anew
   (`set_paused`, `crates/tod/src/operator.rs`; read in the code).
2. Read `started_at_ms` by step 7's second command, and write it down. At another value than that of act 2 of point 2 the
   unit was started again since, as by its restart policy: this one stands in its place. Where none reads, stop.
3. `env -u TOD_FRONT_FOR tod status "$data"`. Good end: status 0, with `paused=yes` and the `paused_at_ms` of act 1 on the
   line that opens with `status at_ms=`.

Judge the source line of `triage`, that of each project, and every `spool` line. The source line of `intake` is left out,
as in act 3 of point 2. At status 0 of act 3 take the first of these that holds, in this order:

1. **`paused=no`, or another `paused_at_ms`:** the pause was lifted, and sessions can have run. Stop, whatever the line
   `source=triage` reads.
2. **`state=stale`** is the expected print more than 60 s behind the source's last check, and no fault of the root. Each
   judged source line then has a line `alert kind=stale` too (`STALE_AFTER_MS`, `crates/tod/src/serve/setup.rs`). The
   counts of that print hold: go on to branches 3 to 5.
3. **No line `spool source=triage`:** go on as "The state" says, by point 3 of the earlier page. **A `last_failure_kind`
   other than `-`,** at any `state`: the last take-in of that source failed. **`unread=-`** is no count. At either of the
   two leave the root paused, and stop.
4. **`pending=0` and `unread=0` on each judged line:** the drain is complete. Go on with point 4. The root
   stays paused until `tod resume`.
   On a root that holds projects the compare
   of point 4 covers a body held from a project's path where the record's line names that project in `project`, by "What
   `project` holds" in `the-senders-records.md` (`Project::held_key`,
   `crates/tod/src/serve/projects.rs`; read in the code).
5. **`pending` or `unread` above 0:** the root is to run sessions again. Read two things in the deployment's record
   first. Where one is not so or the record does not say, leave the root paused, and stop.
   - Nobody else said a pause since the closing word of point 2, so the one that stands is this page's own.
   - The reach read holds, for the copy that point 2 took too. No landed line moves a copy. One that stands elsewhere had
     the flush and the read back of the copy page at that place, and the record names it.

   Where the record does not show the copy of point 2 out of a session's reach, the way back ends here for now, and the
   stop leaves two things changed on the configured root: its pause, and that copy beside `data`. The owner of the root
   says `tod resume` for it, so that its sessions finish the undone bundles at a start behind the reach read; the copy of
   this pass is removed by "Cleanup" on the owner's word, ahead of that start; and this page is begun again from "The
   state" once the count reads 0.

   Ahead of the resume below: where a line `alert kind=budget` names the scope of a judged source whose count is above 0, a
   call was denied at that cap, and the count does not fall while the cap has no room for one. Raise it by `a-scope-at-its-cap.md`,
   up to the start in its step 3, which point 2 makes here, or hand over. In a play the branch else cost a drain and a copy.
   Where both are so, run `env -u TOD_FRONT_FOR tod resume "$data"`. Good end: status 0 with `paused=no`. Set a new
   `at`, write it down, and take point 2 again from its act 2, with the senders still stopped. Where that start or point
   2 ends in a stop, hand over that the root is no longer paused. Take this branch once on the whole way back, since each
   further start can pay for a further session: at a second count above 0 leave the root paused, and stop. This order was
   played by an outside operator ("What was measured").

**At any other status** of a word, whatever it printed, read its line by "The line of a refusal" of step 5. Behind the
end of a holder run the same word again. At every other line stop.

## 4. The compare, and the stop

**Make the compare here. Until it is made send nothing again, and take no first configured start.** It compares each
sender's acknowledged ids with the keys of the configured root. `the-senders-records.md` makes it on the stopped root. It says
how a record is made and what each class says. Set its name first, by `checked="${data:?}" && echo "$checked"`:

- `<checked>`: the path that this printed, that of the configured root. `<second>`: `<root>`. `<back>`: "What the play compared".
- `<stop>`: hand the compare to whoever owns the deployment, and start neither unit. An `absent` line marked 202 is that stop.
- `<when>`: at act 6 behind the compare, for the bodies on the checked send list alone. For each other `absent` and `other` the lists
  below and the check of the standing root's key decide, and not the class.

This root is paused, so `halted` stands for each task that waits for its session and each stored judgment that waits to be
sent, and no line reads `open`. Where that page passes the comparison over, or where `tod check` refuses or does not judge the
root, it accounts for no id: take `<stop>` (none of these runs is played here). Hand
over with the compare each other id that a sender posted to the configured root, and for every id its feed and the
answer that the sender read. The new unit stands stopped with its root paused, and the standing unit stands stopped.
Start neither before the compare. If act 1 behind the compare invalidates it, follow that act for the new unit alone. If
no compare can be made, stop.

A root that the deployment leaves is kept aside with its unit stopped, and a delivery that it handled is not sent to the
other root, since there it is a second task: the compare is what tells such a delivery, and nothing is sent ahead of it.

- *A compare by task alone, as the second play made it:* for each id that a sender's record holds as acknowledged, the
  event and its task on each stopped root, joined by the delivery key. An id with a done task on the configured root is
  not sent. An id that the configured root has under `intake` with no task is sent, behind the check of the standing
  root's key below. The two counts that are expected at 0 at the end of the way back are the ids with a task on both
  roots and the acknowledged ids with a task on neither. The play made it by its own read, on copies of `records/` of
  both stopped roots.

What the play compared:

- *To be sent:* the body of each acknowledged id that holds no done task on the configured root. The bodies held under
  `intake` are among them.
- *Not to be sent:* each body whose id holds a done task there, also where its sender never read the answer.

Set three kinds apart, since no row tells of them. Hand their ids over with the compare, and send none of them before the
deployment's owner decides. A body that a done task there handled is of none of the three: it is not sent, whatever its
sender read. Where two different bodies were posted under one id, the third kind judges both.

- A body for which its sender read neither 202 nor 400, such as no answer, 403 or 503, and whose id holds no done task
  there. Behind a 503 the delivery can stand or be absent
  (`docs/decisions/219-the-four-endpoints-what-each-answer-promises-and-the-sender.md`, *the endpoints' file*). A body
  answered 400 is refused for good.
- A body whose task was cancelled there.
- The bodies of an id that two different bodies were posted under, such as one that stands there under both `triage` and
  `intake`. "A key is unique inside its source" (the entry), and a done task of one body tells nothing of the other,
  which the root can hold, have dropped or never have stored. Two feeds can share an id, and a `dst` id can come first
  with a body that is held and then with a bundle. The body that a done task handled is not sent, and the owner decides
  on the other alone. The stored body tells which one it was: the feed does not, since two bodies can share one source.
  Where the compare cannot tell it, send neither. The standing root keeps one event for an id across all feeds and drops
  a later body behind a 202, so at most one body of an id is sent.

Before putting any body on the send list, check the standing root's `intake` key for that id, across all feeds, by the
`tod` of the standing unit. That root holds no project, so the member `project` goes first: with it the word ends at
`tod check: not judged: a project of the record` or `tod check: the record: line 1: form`, and tells nothing of a key. For each record,
with new files as `<bare>` and `<answer>`:

1. `jq -c 'del(.project)' "<record>" > "<bare>"; echo "$?"; wc -l "<record>" "<bare>"`. Good end: 0, and two equal counts.
2. `tod check "<root>/var/tod/data" "<bare>" > "<answer>" 2>&1; echo "$?"; tail -n 1 "<answer>"`. Keep `<answer>`. Good end: status 1 or 0 with
   the counts. At any other end, such as status 2 with `usage: ` of a `tod` that takes no record, nothing reads a key: send nothing.
3. Match each `line=<n> class=<class>` of `<answer>` with line `<n>` of `<bare>`, by `sed -n '<n>p' "<bare>"`. `class=absent` alone is an
   absent key. A line with no such row is `done`, and at status 0 each is: that allows no send (the three played once).

Only an absent key permits a send. With an
identical stored body, hold the resend: record the existing task's outcome, or hand it over if it is not done. With a
different stored body, or if the key or bytes cannot be verified, send nothing for that id and record it as unresolved.
A 202 on a repeat cannot replace the stored body. Apply this check to the bodies set apart too.

The word's line `source=intake` holds the count of the bodies held under `intake`, `pending=5` for five of them
(played). No word prints their ids. The compare does not tell a bundle that no session touched from one whose session
was charged, so points 2 and 3 stand ahead of it.

Behind the compare, and not before:

1. Read the stop again, since no time bounds it, with `data` still that of `<new>`:
   - step 1's last command prints `MainPID=0` with `ActiveState=inactive` or `ActiveState=failed` on both units;
   - `health.json`, by step 7's second command, holds the `started_at_ms` that you wrote down last in point 3, and
     `<root>/var/tod/health.json`, by that path, the one of "The state";
   - `env -u TOD_FRONT_FOR tod status "$data"` prints `paused=yes` with the `paused_at_ms` of point 3. More than a minute
     behind the source's last check it prints `state=stale` on the source lines and a line that opens with
     `alert kind=stale subject=triage`, and sooner it prints `state=paused` (second play, at 71 s and at 22 s). Both are
     this act's good end where the line that opens with `status at_ms=` holds `paused=yes` with that `paused_at_ms`: go on
     by those two;
   - the record shows each sender stopped since act 1 of point 2, or since a later time that this act had you write down,
     no start of the standing unit since "The state", and both units kept off at a boot.

   At anything else the compare counts no more. Take step 1 on a unit that runs, leave `<root>` as the record keeps it,
   and stop. Hand the lines over with each id that a sender posted since. A start that was refused ahead of the health
   file's write leaves the old `started_at_ms`, so this read narrows the time in which an arrival goes unseen, and does
   not end it. A new compare needs this ahead of it, and the stop of this point then holds anew (not played):
   - *Another `started_at_ms` under `<root>`:* undone work of that root can have run. No act of this page cures it: the
     deployment's owner decides.
   - *A sender that ran, or a unit no longer kept off at a boot:* stop the one and keep the other off again, as the
     record names it, and write the time down.
   - *Another `started_at_ms` under `<new>`, with the pause of point 3:* take point 3 again from its act 2, with the root
     still paused. It gives a new count and a new `started_at_ms`.
   - *`paused=no`, or another `paused_at_ms`:* sessions can have run. At a pause that someone else set, whoever set it
     decides on its end. Else take points 2 and 3 again from act 2 of point 2, behind the reach read.
2. At the good end of act 1 alone: where the standing unit's user lacks a part of `<root>` that "The state" names, hand
   it back as the record says. No landed line gives a command for it (not played). From here a session of the new unit
   can read a root so handed back, but for a build with issue 822's change where the reach read holds for `<root>`. At
   each later stop, hand over that it goes out of a session's reach again ahead of any start of the new unit with no
   pause.
3. "Set the names" for `<root>`: the command above with `<root>` in the place of `<new>`. Write both values down. From
   here `data` names the root that serves, so say no `tod pause` with it.
4. `env -u TOD_FRONT_FOR tod status "$data"`, by the `tod` of the standing unit. Good end: status 0 with `paused=no`,
   with `pending=0` on the line `source=intake` and with `unread=0` on the `spool` line. `state=stale` is no bad end
   here, since the root stood aside, and neither is the line beside it that opens with `alert kind=stale subject=intake`
   (`alert`, `crates/tod/src/render.rs`; read in the code). At `paused=yes` or a count above 0 stop, and hand the lines
   over. A paused service reads healthy, answers 202 and claims no task, and whoever set the pause decides on its end.
   Undone work of this root would run at the start, outside the compare. At any other end stop (not played). The word
   judges the data directory alone (`judged`, `crates/tod/src/serve/wire.rs`): see that the hand-back reached `var`,
   `var/tod` and `var/tod/client` too, which the start judges. Point 3 of the copy page says which files the word writes.
5. Lift what keeps the standing unit off at a boot, as the record names it. Then take step 7 on the standing unit, until
   it has started healthy. Where step 7 names a cure and the same start again, do that first. Where it ends in a stop
   with the standing unit stopped, lay again what keeps that unit off at a boot, as a part of that stop, and hand over
   that act 6 has not begun. A unit that step 7 leaves running, as at the reason `gate`, stays as it runs (this end not
   played).
6. Send only bodies on the checked send list. A body set apart needs both the deployment owner's decision to send it and
   the same destination check. Send no body that a done task on the configured root handled, and at most one body of an id.
   The deployment's record names each sender, and `tod carry` sends the bodies that stand as files in a directory of their
   own (`the-carry-word.md`; not played here). Give it a fresh record for this root and this batch: a new directory, with no
   `.carried` beside it ahead of the first pass. Good end: the answer 202 for each body, and behind `tod carry` a `202` line
   in that record for each one, since `left=0` alone does not say it. The answer says
   that the body is durable, and not that it ran (the endpoints' file). A body answered 400 is refused for good: hand its
   id over. At any other outcome the sender sends that body again under the same `id`, and the root drops a repeat (the
   same file).
7. A sender sends each event again by itself until it has read 202 or 400 (the same file), so also one that the
   configured root answered 503 or 403. Let a sender run again only where the deployment's record shows that it holds
   back the bodies that are not to be sent and those not yet decided. Every other sender stays stopped: hand it over.
   A sender of `/v1/intake/<word>` posts to `/v1/intake` from here on: the standing root answers the other path 403. Where
   that sender uses `tod carry`, the word then takes no path word, and its record is moved away by step 3 of
   `the-carry-word.md`. The next pass sends every file that stands in the directory, so take each file that is not to be
   sent out of it ahead of that move.

Played, eight rows with a full drain. Without the compare 5 of 5 bodies held under `intake` had a task on neither root
(four rows), and 3 of 3 bundles whose answer the sender had not read were handled twice (two rows). With it both counts
were 0, and neither root's word marked a second task. 60 of 60 held bodies sent to the standing unit were done at the
first read (two rows).

## 5. The end

The configured root stays paused by the first word of point 3, as act 1 behind the compare read it, and its unit stays
stopped, at a boot too. No landed line gives what keeps a unit off: the deployment's record names it, as "Which root
serves" of the copy page has it. `tod resume` lifts the pause, so do not say it on this root. Behind the last send read
`started_at_ms` in `<new>/var/tod/health.json` once more. At another value than the one written down last in point 3, do
as "Where the host restarted" says for the time behind the standing unit's start (not played).

Played: with the root not paused, one start by hand ran 3 of 3 bundles that had gone to the standing root and charged
each, in two plays. With the root paused, the unit read `healthy` with `triage` in the state `paused` and ran none in
about 54 s, in two plays.

## Cleanup

Point 2 leaves a copy beside the configured root's data directory. "Cleanup after recovery" of the first procedure says
how it is kept and removed, on the owner's recorded word alone. Its command builds the path from `data`, so set the
names for `<new>` again first. It does not reach a copy that stands elsewhere: keep that one. A later start of the new
unit with no pause needs the reach read, for `<root>` and for each copy that stands. That read is no leave to say
`tod resume` (point 5). This page gives no removal of the configured root.

## What was measured

*Played:* an outside play of 28 December 2026 at `a61af22a016d` on one host with XFS, by a build with the feature
`agent`. The play's test program started the service's library entry in units of the user's manager with
`Restart=on-failure`. The provider was a stand-in that calls nothing, and the agent was the repository's test agent.
Each session ran under `TOD_SESSION_TEST_NO_UNIT` with no unit. Where one ran again, each working place had been emptied
by the operator (`var/tod/agent/work/<task id>`),
with the unit stopped, as a session's unit leaves it. The standing service was the same library entry with no name set.
A row is one run where it gives no count, and no figure is a bound. Beside the rows that the text marks:

- **The landed commands.** Each ended as its line says: 108 of 108 in the four plays with the compare and a full drain,
  27 commands a play, and 158 of 158 in four plays of a copy laid back by step 6. Four acts had no line in the pages as
  they stood: the drain read on the row `triage`, the compare, the hold of a resend, and the start of the standing unit
  on the root kept aside.
- **Ahead of issue 729's change** the word printed no line `spool source=triage`. On 15 of 216 stops of a fresh configured
  root it ended at status 0 with `pending=0` and `unread=0` over one undone acknowledged bundle, and on 56, those 15 among
  them, it counted too few. Point 3 was four words then, the pause, a start, a stop and the status word: `pending` counted
  every undone bundle, 49 of 49.
- **The word behind a stop (point 3).** The shares 15 and 56 of 216 are of one timing: three bundles a stop and sessions
  about 60 ms apart. On a root with no configuration the word's `pending` and `unread` summed to the undone ids in 120
  of 120 stops. 30 of these had an undone id, and none had one in the spool alone.

*The second play:* an outside play of this page on 29 December 2026 at `63f3edd18833`, one run a row, on one host with
XFS at `reflink=1`, in units of the user's manager and with no root's rights. A program of the play started the service's
library entry in the build with the feature `agent`, since the binary's `serve` hands a session to a session's unit; each
word was the release binary's. The agent was the repository's test agent, with no unit of a session and no provider call.

- **The acts.** 100: 82 at the good end, 12 at another end that the page names, 3 at one `healthy` reading of step 7's
  two, 3 not run at a password prompt.
- **The four words,** five times: `pending` 3, 0, 3, 0 and 0, the bundles that the sender had acknowledged less those
  that the root had handled.
- **The compare,** at 31 and at 34 ids: 0 with a task on both roots, 0 acknowledged with a task on neither.
- **The sessions.** 14 for 12 bundles.

*A root that holds projects:* outside plays of 29 December 2026 at `92e8ff88e7e2`, or at the commit that the text names,
one run a row on one host, with a made provider and a test agent. In one the wait ended at its longest: `source=triage`
read `pending=0` and a project's line `pending=1`, so it took branch 5, and ended with nothing to send. One play of this
page as of `4452566dbd35` met 42 compared ends. In the list below the wait is of a root with no project.

*New with issue 729:* the drain and point 3 read one print each, point 3 makes no start, and branch 2 does not stop. The
builder ran their commands on 30 December 2026 at `aa8a7655e9c7` and `1294163cc325`, on made roots on one host, with no
session and a test client in the front's place: a running service at 0; a stopped root at each of the branches, branch 3
by a planted failure and branch 5 at `unread=1`, with its resume and the drain behind it; and a unit that its restart
policy started again in the drain. Each ended as the page of its commit says. An outside operator then played the page
of the second commit on one host, with sessions at work: in 158 ends of 158 the one print counted each answered delivery
that was not done, and point 3 ran to each branch, branch 5 whole, in 57 typed acts. The next list keeps branch 1.

*Measured* (point 1, the word of an earlier build): one outside measurement of 28 December 2026 on one host, aarch64 and
XFS, each of the three roots once. *The root behind `tod spend`* (point 1): one outside play on a test build with a made provider and
no session unit; no line here names the commit of either build.

*Read:* the lines of today's binary and the places in the code, at `1fd9b06ac0a4`.

**Not played:** the stop at `unread=-`; the way on by the earlier page; act 2 of point 2 again at a line `service status=`
(the print was read); the current process's journal on entry with the unit running; an occupied destination key; a start
on a root whose spool's log is in the state that
point 1 names, and act 4 behind the compare on such a root by a build ahead of issue 587's change; a start on a root
whose record store's log is in the state that point 1 names, and act 4 behind the compare on such a root by a build
ahead of issue 577's change; the compare by a landed word; `tod resume` on the kept root;
a pause said through the running service; a pause that someone else set or that was lifted; a configured root that serves
on behind a refused start; a drain that did not end in the longest wait; a start that the lines of the copy page ask for;
a root with projects outside those plays; a session's unit, and so what a session can read beside `data`; a take-in that
failed by itself; a root kept aside that is paused, undrained or under another user; a stop that
changed ahead of the start of the standing unit; a guard against a boot that is laid or lifted; a body of the three
kinds set apart; a real provider, agent or sender; the default build's binary as the standing service; the system's
manager; a read of the holders with root's rights; a boot.
