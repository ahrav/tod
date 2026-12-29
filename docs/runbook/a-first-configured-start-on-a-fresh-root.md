# A first configured start on a fresh root

## The state

*The standing unit* serves `<root>` with none of the nine names of
`docs/decisions/550-the-agent-s-names-the-construction-site-and-its-working-figu.md` (*the names' file*) set in its
environment. A *configured* unit, one with any of them set, is to serve in its place. Or a start ended at status 1 with
a line of "The refusal lines" below: begin there.

A root is configured or it is not, from its first start on. A configured start refuses a root that holds the source
`intake` alone, and it makes a fresh root with the sources `triage` and `intake`. So *the new unit* is to serve
`<new>`, a fresh directory, and `<root>` is kept aside.

**Point 7 is a stop that no landed line passes.** Where the deployment has no way of its own to make the compare of
that point, stop ahead of point 2, with the standing unit and its senders left as they run, and the new unit held off as
point 1 has it.

*The entry* is `docs/decisions/550-a-service-configured-for-the-agent-holds-two-sources-and-ano.md`, *the launch's
file* `docs/decisions/551-a-triage-session-is-handed-the-prompt-and-three-typed-values.md`, and *the directories' file*
`docs/decisions/551-the-agent-s-directories-are-fixed-names-under-the-judged-roo.md`. *The first procedure* is
`a-start-refused-by-the-word-rows.md`, and *step N* a step of it. *The copy page* is `a-copy-of-the-data-directory.md`:
a point of it is written with its name, and a bare *point N* is one of this page. *The word* is the command of check 3
of step 5, and *the document* the answer of `GET /v1/health`. *No line* marks an act for which no landed line and no
code gives a command: read what the text names there instead. `README.md` says how to read `<root>`, `<data>`,
`<unit>`, *status* and *stop*.

## Set the names

    data=$(realpath -e "<root>/var/tod/data") && at=$(date -u +%Y%m%dT%H%M%SZ) && test -d "$data/records" && echo "$data $at"

Good end: status 0 with one line, the path and the time. Write both down. "Set the names" of the first procedure says
what to do at any other end, in a new shell and where the host restarted.

## 1. The fresh root and its unit

Take this point while the standing unit still runs. A stop here leaves it running.

**The directory.** `<new>` is the directory of the copy page's point 4, by what that point asks of it and the reads
that it gives. Its place counts too, since "a start does not refuse a root for its place" (a limit of the directories'
file). Take a `<new>` outside each of these, where a root starts no session:

- below *a home*, which is `/home`, `/root` or `/run/user` and no other path (`HOMES`,
  `crates/tod-sandbox-unit/src/unit.rs`);
- under `/run`, `/tmp`, `/var/tmp`, `/dev/shm` or `/dev/mqueue`;
- at a resolved path with a byte other than an ASCII letter, a digit or one of `/._-+@` (`plain`, the same file).

The name is set by the command of that point:

    new=$(realpath -e "<new>") && test -d "$new" && echo "$new"

Good end: status 0 with the path. Check, as that point says, that the printed `new` lies outside `data`: it neither
equals the recorded path nor begins with that path followed by `/`. Check the same against the part of the recorded path
ahead of `/var/tod/data`: point 8 can change the user of all that stands below `<root>`, and the copy page asks the check
of `data` alone. At any other end, and where you cannot tell, stop.

That point also asks that `<new>` hold no `var`. What reads it: no line. List the directory, and take another `<new>`
where `var` stands, since an earlier try can have left it, or where the listing fails.

Take no `mkdir`, no mark and no copy of that point. The first configured start makes `<new>/var/tod/data` itself (point
8), and a root made by a copy of `<data>` holds `intake` alone, which a configured start refuses (row 1).

**The unit.** This command prints the path that `new` holds behind `WorkingDirectory=`. At anything else, stop:

    systemctl show -p WorkingDirectory <the new unit>

Then take step 1 on the new unit to its good end, ahead of its first start, and hold off whatever starts it until point
8. What keeps it off at a boot: no line. Read it in the deployment's record and do it now, since a start of this unit
makes `<new>` a configured root, also where its bind is then refused (`wire`, `crates/tod/src/serve/wire.rs`). This hold
stands until point 8, and it stands again wherever `<root>` is to serve.

**The nine names:** no line gives the unit's own lines for them. The table of the names' file holds each name with its
form and says which are needed. Read the unit's lines in the deployment's record against it, and that its program is a
build with the feature `agent`. Stop where the record does not hold them. Behind each change of a unit's lines, here and
in "The refusal lines", read there too that the unit's next start uses the change: no line. Stop where it does not say.
`TOD_SPEND_CAP` is the cap in billionths of a dollar, and "a root keeps the cap of its first configured start" (the
entry). Set no `TOD_PROJECTS` by this page: that tenth name and its refusals stand in
`docs/decisions/605-a-project-is-a-scope-and-a-source-cursor-below-the-triage-ro.md`.

**The host's readings.** Stop unless the deployment's record shows each of the lines DH-2 to DH-7 of issue 533 as passed
on this host. A line that is absent, open or failed is a stop. In DH-2 to DH-5 a pass is an attempt that failed inside
the unit while the same attempt succeeded in its control row, and these four count only since the last change of the
host's image, of its service manager or of the service's unit file. By the launch's file and the entry the lines are read
on a scratch root of the deployment's host, ahead of the first configured start. No line here reads them, and a pass says
what was read on that host at that time. A play with the repository's test agent is no deployment and stands outside this
stop.

**The record.** From point 3 on, a stop leaves the service down, and the second paragraph of point 7 says how `<root>`
serves again once whoever owns the deployment says so. So read in the record now, and stop here where it does not say:

- what points 2, 6, 7 and 9 ask of it, and what takes back each act of point 6;
- what the copy page's points 1 and 3 ask of it: the path of the `tod` that the standing unit starts and, where you hold
  no root's rights, each program that can reach `<root>`.

Take now too the reads that the copy page's point 1 gives ahead of a stop, and see that `xfs_io` lists `syncfs`, as step 3
has it. Each later point keeps its own reads and its own stop.

## 2. The senders stopped, and the drain

**The senders:** no line stops one. Read in the deployment's record the name of each sender and what stops it, for all
of them ahead of the first act, and stop where the record does not say. Then stop each sender, and read each as stopped
by what the record names. Stop where one is not. The standing unit runs on.

**The drain.** The entry says: "With its senders stopped, the drain has ended where the health document reads `unread`
0 and `pending` 0 for `intake`." The command that reads the document: no line. Where the deployment's record names what
reads it, wait for 0 and 0 there, for a time that you set ahead of the first sender's stop. That time is a choice and was
not played. Where a count stands above 0 at its end, or the document reads `paused` true, stop: the standing unit serves
on, and point 7 says where to read what starts the senders again. Counts that stand still are no verdict, since a task can
rest (point 5). With no such reader go on: point 5 is the typed read.

Beside the running service the word is no read of the drain. It ends at status 3 with this line, which is no fault here
(played; `UNNAMED`, `crates/tod/src/forward.rs`):

    tod status: another process holds the root, and no front is named for it

## 3. The stop

Take step 1 on the standing unit, as it stands. Good end: status 0, then `MainPID=0` with `ActiveState=inactive`, as
played. Step 1 takes `failed` too, and says what its other ends mean.

## 4. The copy and the read back

Take the copy page's points 1 to 3 as they stand, but for the start of the unit behind the status 0 of its word, and
ahead of every word of `tod`. Good end: the good ends of its points 1 and 2, and its read back at status 0 with no line.
The copy page says what the other ends mean, and that these ends judge no copy. A read back at status 1 with a line
`Only in ...` discards the copy: take it again as that page says, with a new `at` (played twice). Where the next read
back differs too, stop: a bound of this page's choice.

The word that closes the taking there is the read of point 5 here. The start that the copy page gives behind it is taken
at no pass of point 5: the cure there holds the one start.

## 5. The drain's read

Run the word by the path of `tod` that the copy page's point 3 asks for:

    env -u TOD_FRONT_FOR tod status "$data"

Good end: status 0, with `pending=0` on the line that opens with `source=intake` and `unread=0` on the line that opens
with `spool source=intake`. Write the status and both counts down.

- **Status 0 with another count:** the root is not drained, and the status alone does not tell it. Behind a stop ahead
  of the drain the word ended at status 0 while its counts summed to the acknowledged ids with no done task, 3, 2, 2
  and 3 (played, 4 of 4). The transfer waits for 0 and 0.

  Where the line that opens with `status at_ms=` holds `paused=yes`, stop: a paused store claims no task (`claim`,
  `crates/tod-kernel/src/leases/mod.rs`). Otherwise take the cure, with the senders still stopped: start the standing
  unit by step 7, to its second `healthy`; stop it by step 1; set a new `at` and write it down; take the copy page's
  points 1 to 3 again, and read this word again. Repeat it until the word reads 0 and 0, and stop where a repeat lowers
  neither count. That is a bound of this page's choice, since a task can rest longer than a repeat takes. At either stop,
  and at one of points 6 and 7, `<root>` can serve as point 7 has it.

  The cure was played once in each of the 4, and the play waited on the document ahead of the second stop, for which
  there is no line. A task under the stopped process's lease rested about 28 s on (two rows). A repeat told by the word
  alone was not played, and neither were the two stops.
- **Status 0 with `unread=-`:** a read of the spool failed (`dash`, `crates/tod/src/render.rs`). That is no count: stop.
- **Any other end:** read it by the copy page's point 3, and come back to this point ahead of any start.

## 6. The root kept aside

`<root>` stays where it is, with its data directory at `<root>/var/tod/data` and its unit stopped. The entry says: "The
root aside stands outside `var/tod`". That holds of the fresh root's `var/tod`, and `<root>` stands outside it, since
`<new>` is another directory. A copy aside in `var/tod` beside an absent `data` is an entry that no start makes, and a
configured start beside it ends at status 1 (row 2).

- **Its place and its user.** The launch's file says: "So a deployment keeps a root aside below a home, or under
  another user, before a configured service starts." A home is one of the three paths of point 1: a user's home directory
  at any other path hides nothing from a session. The copies of points 4 and 5 hold the bytes of `<data>`, and so does
  each other copy of it that was kept, a discarded one too. This page asks the same for each that the service's user can
  read, at any place. What lists them: no line. Where `<root>` or a copy stands below no home and under the service's
  user, what changes its user: no line.
- **What keeps the standing unit off at a boot:** no line, as "Which root serves" of the copy page has it.

Read each in the deployment's record, with what takes it back, and stop where it does not say. Take neither act yet: they
wait for point 8, since a start refuses a root of another user and the standing unit can have to serve at point 7.

## 7. The compare of each sender's ids

**No line, and a stop.** The compare is with the keys that the standing root holds. It takes in the ids that each sender
holds as acknowledged, and each id that it still holds to send, whatever answer it read or missed. Only 202 and 400 retire
an event at its sender (`docs/decisions/219-the-four-endpoints-what-each-answer-promises-and-the-sender.md`, "The sender's
rule"): behind a 503, an answer of the front's own, a timeout or a closed connection the delivery may stand on the root.
The compare has passed where each of these ids is read as held there or as absent there. No landed line prints a key or
reads a sender's record. Stop here: send nothing again, and take no first configured start.

Where a root is to serve meanwhile, take step 1 on the new unit and hold it off as point 1 has it. Then start the
standing unit by step 7, as the copy page's point 3 ends. What starts its senders again: no line. Read it in the
deployment's record. That root then takes in and handles anew, so begin this page again at "Set the names" ahead of a
later transfer.

Points 8 and 9 are typed behind that compare alone. Played: without it, 3 answers that a sender had not read were 3
second tasks, in each of 3 plays. With it, or with no answer unread, there were 0 in 11. No row is of an id that a sender
kept behind an answer that it read, such as a 503.

## 8. The first configured start

Take this point only where the deployment's record holds the good ends of points 1 to 6 and the compare of point 7 as
passed. It opens with three acts, in this order. Each stop here leads to "A refused start or a stop" below.

1. **`<root>` was not started since.** Take step 1 on the standing unit. Its first reading, ahead of the stop, holds
   `MainPID=0`. Then read the unit's start lines by the command of step 2:

       journalctl -r -o short-iso -g 'tod serve: started on ' -u <the standing unit>

   Good end: the newest line is older than the last `at` of `<root>`. Compare the two in one zone: `at` is UTC, and
   `short-iso` prints the local time with its offset. No line is a stop, since that unit did start before. At a process, a
   newer line, or a restart of the host since point 3, the drain and the compare count no longer: stop. A start that was
   refused ahead of its listener, or that ran under another unit, leaves no line here.
2. **`<new>` is fresh still.** Run the command below that sets the names for `<new>` once, with the path that point 1
   printed. Good end: status 1 with the line `realpath: <new>/var/tod/data: No such file or directory`, that path in it
   (played). Any other end is a stop: at status 0 a root stands there, at status 1 with no line a data directory with no
   `records`, and a line such as `Permission denied` read nothing. The command leaves `data` empty, or on `<new>`.
3. **The two acts of point 6,** each read as done, as the record names both. Stop where one does not hold.

Then lift the hold of point 1 from the new unit, and run the commands of step 7 for it, with the names set again behind
the start:

    from=$(date '+%F %T') && echo "$from" && systemctl start <the new unit>

Write the time down. `systemctl start` ended at status 0 at a refused start too (played), so its status says nothing of
the start. Then set the names for `<new>`:

    data=$(realpath -e "<new>/var/tod/data") && at=$(date -u +%Y%m%dT%H%M%SZ) && test -d "$data/records" && echo "$data $at"

- **Good end:** status 0 with one line, the path below `<new>` and the time. Write both down. From here on `data` names
  the fresh root: set it again ahead of any act on `<root>` or on a copy of it.
- **Status 1 with `realpath: <new>/var/tod/data: No such file or directory`:** no data directory stands there. Behind
  the start, read the lines of this start and `systemctl show -p MainPID <the new unit>`, as step 7 has both. With an
  id above 0 and no refusal the start is under way: set the names again, and stop where that ends the same a minute on.
  Otherwise the start was refused or never ran: go on as at a refused start below.
- **Any other end:** the path is wrong; correct it and run the command again.

Then take the two reads of step 7:

    : "${data:?}" && cat "${data%/*}/health.json"
    systemctl show -p MainPID <the new unit>

Good end: started healthy, as step 7 has it, with the second reading a minute behind the first. Step 7 says what each
other reading means. At the reason `gate` it leaves the unit as it runs.

**Read that the start was configured,** ahead of point 9. A start with none of the nine names makes a root of `intake`
alone and reads healthy too, and `health.json` does not tell the two apart. Take step 1 on the new unit. Then run the
word, by the `tod` that this unit starts:

    env -u TOD_FRONT_FOR tod status "$data"

Good end: status 0 with a line that opens with `source=triage`. Start the new unit again by step 7, to its second
`healthy`, and go on to point 9. At status 0 with no such line the start was not configured: send nothing there and stop,
since a configured start refuses that root (row 1). At any other end, stop. The line tells the mode alone, and the value
of no name.

**A refused start or a stop.** Behind a refused start, take step 1 on the new unit, and find the line in "The refusal
lines". At a line that is not there do what step 7 says. A start that is refused behind the making of the data directory
leaves `<new>` a configured root with the cap of that start (`build`, `crates/tod/src/serve/setup.rs`). No row stands for
a further start on it, so a later try takes another `<new>` from point 1, and so it does at a `<new>` that is not fresh.

While no body was sent to `<new>`, `<root>` can serve as point 7 has it: with step 1 taken on the new unit, its hold of
point 1 laid again, each act of point 6 taken back as the record names it, and the names set for `<root>` ahead of step 7.
"An unconfigured start still serves the root kept aside." (the entry).

## 9. The senders' turn

**No line** binds a sender or starts one. A configured service is bound only to feeds whose bodies it handles: "a
bundle or an empty delivery of the feed `dst` goes under `triage`, every other accepted body under `intake`" (the
entry), where it is held and gets no task. Read in the deployment's record each feed, what the service does with its
bodies, and what starts its sender. Keep a sender off where the record does not say.

**From the first body sent to `<new>` on, a start of the standing unit is no way back by this page.** That way is a
page of its own, where the list of `README.md` holds it.

- **A sender's own bounded set** of ids that point 7 read as absent may go to `<new>` more than once, since a repeat is
  folded inside one root (played, 120 of 120, with the first sending at rest).
- **Nothing that the standing root holds** goes to `<new>`, and no id that point 7 left open, since there it is a second
  task with a charge of its own (played, 60 of 60 in four rows).
- **The units of a region.** A set sent again met about 32 calls a region in one window of 105 s (`WINDOW_MS`,
  `crates/tod/src/serve/agent.rs`), at `TOD_REGION_UNITS` of 100,000 with two regions, and the sessions past them ended
  with no result (played, one row: one host, one setting and one size of a call; no bound).

## 10. Reading a configured root, with no step

- **A drain** is read on the row `triage` of the document of the running service, at `unread` 0 and `pending` 0. The
  word on a stopped root is no such read, and its `spool` line is of `intake` alone: on 15 of 216 stops of one timing
  it read drained with a bundle undone (played, three bundles a stop and sessions about 60 ms apart).
- **The row `intake`** reads `busy` with `pending` above 0 for good once a body of another feed is held (played, two
  rows: `intake` `busy` at `pending` 5 beside `triage` `quiet` at 0). The entry's Limits say of its `old_work`: "On a
  configured service the row `intake` of the health document reads `old_work` `true` from the time a held event is
  older than that cursor's bound, and keeps it, since the event stays pending. No old-work alert is raised for `intake`
  there." The document's `status` does not follow `old_work` (2,234 of 2,234 documents of one outside measurement at
  `c68eefe9b67e`, which is no row of the play).
- **What the service starts:** "each grant of a task of the source `triage` starts one `tod peer`, whose course hosts
  at most one session" (the launch's file). The entry's "So a configured service starts no session and makes no
  provider call." held until that launch landed. A session can start now, and its provider calls are charged.
- **While tasks wait for a region's units,** `triage` reads `pending` above 0 with the document's `leases_held` at 0,
  and the health file reads `healthy`. The journal holds the line below for a task every 30 s for up to eight grants,
  then none for about 5 minutes. In the one row played, with the working places (`var/tod/agent/work/`, the directories'
  file) kept empty, that was no stuck service: 65 of 65 tasks were done by 547 s, none lost and none charged twice. Behind
  eight grants with no step the rest "doubles to its ceiling" (the launch's file). The line alone does not tell this wait
  from a fault of the provider, which prints it too (`Cause::word`, `crates/tod/src/peer/mod.rs`).

      tod peer: task <id> ended with no result: call-recover

- **Alerts** are read beside a running service at the operator's endpoint. Its command: no line. The deployment's
  record names what calls it.
- **A directory beside a configured `<data>`** can be read by each session: a unit hides the data directory and the
  agent's directory there, and nothing beside them (the launch's file). Such are each copy of the copy page and of step 3,
  and the directories that step 6 moves aside. Ahead of a start or a `tod resume` that lets a session run, this page asks
  of each what point 6 asks of a copy. What moves one or changes its user: no line. The record then holds its place and
  its user, and a copy that step 6 lays goes back to the service's user first.

## The refusal lines

Each of these lines ends the process of a start at status 1. Read it in the journal, by "The lines of this start" of
step 7. `<root>` and `<data>` in a line are those of the unit that was refused, and step 1 is taken on that unit.

**Where you begin here,** no name is set. Read the line by `journalctl -r -o cat -u <unit>`, which asks for no `from`.
Ahead of each start by step 7 below, run "Set the names" with the root of the unit that you start in the place of
`<root>`. At row 2, and at row 4 on a fresh `<new>`, no data directory stands yet, and that command ends at status 1.

Where a cure changes a unit's lines, point 1 says what to read ahead of the start. At the same line again behind its
cure, with the same name in it, stop.

| | The line | It means | Act |
|---|---|---|---|
| 1 | `tod serve: stores: <data>/records: the root holds intake alone, and a configured service needs a fresh root` | a configured start on a standing root, or on a copy of one | step 1; the act below; then this page from "Set the names" and its point 1 |
| 2 | `tod serve: stores: <root>/var/tod/data-aside-<time>: an entry that no start makes, beside an absent data` | a configured start beside a copy aside and no `data` | step 1; point 6, and the act below |
| 3 | `tod serve: stores: <data>/records: TOD_SPEND_CAP is unset or differs from the stored triage cap, <cap>` | a start with no configuration, or under another cap, on a configured root | step 1; the root serves under its first cap alone, `<cap>`, by the act below; the page of the way back, where the list of `README.md` holds it |
| 4 | `tod serve: agent: <NAME>: absent`, the same with `outside its form`, and `tod serve: agent: the feature agent: absent from this build` | a name of the nine, `TOD_PROJECTS` with none of the nine, or the build | step 1; the unit's lines for the name, or its program, by point 1; then the act below |

- **Row 1** (`capped`, `crates/tod/src/serve/wire.rs`). Read in the deployment's record which root is to serve, and stop
  where it does not say. Where the refused unit is that of `<root>`, take the nine names out of its lines, and
  `TOD_PROJECTS` where it is set. What takes them out: no line. Read it in the record. Where the refused unit is that of a
  copy, hold it off as point 1 has it: that `<new>` is not fresh, and point 1 asks for another. Then, where the unit of
  `<root>` does not run, start it by step 7 ahead of this page, and behind a copy as "Which root serves" of the copy page
  has it. A build of a higher form level has raised the record store ahead of this refusal (`open_on`,
  `crates/tod/src/stores.rs`, which `wire` runs ahead of `capped`), and `a-first-start-that-raises-the-record-store.md`
  says which builds then serve it. Played, two plays alike, under a unit with a restart policy: status 0 at
  `systemctl start`, the line five times in the journal, the unit `failed` 6 s on, and `health.json` at `unhealthy` with
  the reason `stores`.
- **Row 2** (`set_up_named`, `crates/tod/src/serve/setup.rs`). The line names any entry of that kind, and a start with
  no configuration prints it too (read in the code). Move nothing and remove nothing there. A `<new>` refused so is not
  fresh: take another by point 1. At `<root>` itself, and at a root that has served, stop. Played, two plays: five starts
  at status 1 with the line, and the unit `failed`.
- **Row 3** (`capped`). The line tells what the root asks for, and gives no leave to spend.
  - At the first configured start on `<new>`, that root is not fresh: take another by point 1.
  - On a root that started healthy as configured before, set `TOD_SPEND_CAP` to `<cap>` with the other names in the
    unit's lines, by point 1, and start it by step 7. Do so only where the deployment's record of today names this unit
    as configured and `<cap>` as its cap.
  - Where the record names another cap, where the names were taken out on purpose, where it does not say, and where the
    line holds `unread` for `<cap>`, stop. Another cap needs another fresh root.

  Played: a start at status 1 with the line, 8 of 8 and 26 of 26. The cure was not played.
- **Row 4** (`crates/tod/src/serve/agent.rs`) is read in the code, in the names' file and in three landed cases, and was
  not played: `a_needed_name_that_is_absent_beside_a_set_one_ends_the_start_with_its_line` and
  `a_value_outside_its_form_ends_the_start_with_its_line` (`crates/tod/tests/start/configuration.rs`), and
  `a_build_without_the_feature_refuses_a_start_that_names_the_agent` (`crates/tod/tests/agent_absent.rs`). Behind the
  cure:
  - where no data directory stands at the new unit's root, take point 8 again;
  - where the record shows that this root started healthy as configured before, start its unit by step 7, under the cap
    that row 3 asks for;
  - where a refused first start left the data directory, take another `<new>` by point 1;
  - where the refused unit is that of `<root>`, which holds `intake` alone, take the names out and start it, as at row 1;
  - where you cannot tell, stop.

  `TOD_PROJECTS` with none of the nine ends a start with `TOD_AGENT: absent`, or with the line of the build. Neither names
  it, so take it out too. A line that names it is of the file on that name (point 1). A start refused so touches no path
  of its root (`start_under`, `crates/tod/src/serve.rs`), so a `health.json` that stands is of an earlier start.

## Cleanup

The points leave the copies of points 4 and 5, the root kept aside, and each `<new>` that was refused or was not fresh.
Record such a `<new>` as discarded and keep it, since no line removes it. "Cleanup after recovery" of the first procedure
keeps and removes a copy, a discarded one too, on the recorded word of whoever owns the deployment. Its command builds
the name from `data`, so set `data` for `<root>` first. Where point 8 changed the user of `<root>`, the service's user
reads neither it nor its copies: run both commands as the user that the deployment's record names for them, and keep the
copy where it names none. This page removes nothing of `<data>`.

## What was measured

*Played:* an outside play of 28 December 2026 at `a61af22a016d`, whose `docs/runbook/` equals that of `7d937f78650c`,
on one host with XFS. The build held the feature `agent`. The play's test program started the library's entry of the
service in units of the user's manager with `Restart=on-failure` and `RestartSec=500ms`. A stand-in provider called
nothing, and the repository's test agent ran each session under `TOD_SESSION_TEST_NO_UNIT` with no unit. A row is one
run where it gives no count, and no figure is a bound. The text marks its rows of this play, and these stand beside
them:

- **The way out:** 14 plays of 41 commands, each command at its good end.
- **An early stop** ahead of the drain (point 5): four plays.
- **The refusals:** two plays of 35 commands.
- **A held feed** (point 10): two rows of 41 commands.
- **A configured root laid back by step 6 of the first procedure.** The prices and the cap were made for these rows.
  - Four plays, with the working places emptied while the unit was stopped: 3 of 3 undone sessions ran again, and 492
    billionths of a dollar stood in no spend record of the root that serves. In two of them a receipt, the line number
    of a report in `sink.jsonl`, was given out again to another report (4 of 4 numbers).
  - Three plays: the provider was called for 43,060 billionths above the cap.
  - Two plays, paused ahead of step 7: no call in 40 s.
  - One play: `tod resume` behind that pause ran the two sessions again.

**Not played:** the page as worded; the compare by a landed word; a session's unit; a real provider, agent or sender;
the default build's binary as the standing service; the system's manager; a read of the holders with root's rights; a
boot. Of this page's own acts these have no row either: the stops of points 2, 4, 5 and 8, the read of the start lines
and the read of `source=triage` in point 8, the way back to `<root>` behind a refused first start, and the cures of the
refusal lines.
