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
that point, stop ahead of point 2, with the standing unit and its senders left as they run.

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
file). A root below a home, or under `/run`, `/tmp`, `/var/tmp`, `/dev/shm` or `/dev/mqueue`, starts no session, and
neither does one with a byte in its path that a session's unit does not admit. Take a `<new>` outside each of them.

    new=$(realpath -e "<new>") && test -d "$new" && echo "$new"

Good end: status 0 with the path. Check, as that point says, that the printed `new` lies outside `data`: it neither
equals the recorded path nor begins with that path followed by `/`. At any other end, and where you cannot tell, stop.

Take no `mkdir`, no mark and no copy of that point. The first configured start makes `<new>/var/tod/data` itself (point
8), and a root made by a copy of `<data>` holds `intake` alone, which a configured start refuses (row 1).

**The unit.** This command prints the path that `new` holds behind `WorkingDirectory=`. At anything else, stop:

    systemctl show -p WorkingDirectory <the new unit>

Then take step 1 on the new unit to its good end, ahead of its first start, and hold off whatever starts it until point
8.

**The nine names:** no line gives the unit's own lines for them. The table of the names' file holds each name with its
form and says which are needed. Read the unit's lines in the deployment's record against it, and that its program is a
build with the feature `agent`. Stop where the record does not hold them. `TOD_SPEND_CAP` is the cap in billionths of a
dollar, and "a root keeps the cap of its first configured start" (the entry). Set no `TOD_PROJECTS` by this page: that
tenth name and its refusals stand in
`docs/decisions/605-a-project-is-a-scope-and-a-source-cursor-below-the-triage-ro.md`.

**The host's readings.** Where `TOD_AGENT` names a real program, stop unless the deployment's record holds the results
of the lines DH-2 to DH-7 of issue 533. By the launch's file and the entry they are read on a scratch root of the
deployment's host ahead of the first session of such a program. No line here reads them.

**The record.** Read in it now what points 2, 6, 7 and 9 ask of it, and stop here where it does not say. From point 3
on, a stop leaves the service down.

## 2. The senders stopped, and the drain

**The senders:** no line stops one. Read in the deployment's record the name of each sender and what stops it, for all
of them ahead of the first act, and stop where the record does not say. Then stop each sender. The standing unit runs
on.

**The drain.** The entry says: "With its senders stopped, the drain has ended where the health document reads `unread`
0 and `pending` 0 for `intake`." The command that reads the document: no line. Where the deployment's record names what
reads it, wait for 0 and 0 there. Otherwise go on: point 5 is the typed read.

Beside the running service the word is no read of the drain. It ends at status 3 with this line, which is no fault here
(played; `UNNAMED`, `crates/tod/src/forward.rs`):

    tod status: another process holds the root, and no front is named for it

## 3. The stop

Take the reads that the copy page's point 1 gives ahead of a stop. Then take step 1 on the standing unit, as it stands.
Good end: status 0, then `MainPID=0` with `ActiveState=inactive`, as played. Step 1 takes `failed` too, and says what
its other ends mean.

## 4. The copy and the read back

Take the copy page's points 1 to 3 as they stand, ahead of every word of `tod`. Good end: the good ends of its points 1
and 2, and its read back at status 0 with no line. The copy page says what the other ends mean, and that these ends
judge no copy. A read back at status 1 with a line `Only in ...` discards the copy: take it again as that page says,
with a new `at` (played twice).

The word that closes the taking there is the read of point 5 here. Behind its status 0 the copy page starts the unit.
Do not take that start at any pass of point 5: the cure there holds the one start.

## 5. The drain's read

Run the word by the path of `tod` that the copy page's point 3 asks for:

    env -u TOD_FRONT_FOR tod status "$data"

Good end: status 0, with `pending=0` on the line that opens with `source=intake` and `unread=0` on the line that opens
with `spool source=intake`. Write the status and both counts down.

- **Status 0 with another count:** the root is not drained, and the status alone does not tell it. Behind a stop ahead
  of the drain the word ended at status 0 while its counts summed to the acknowledged ids with no done task, 3, 2, 2
  and 3 (played, 4 of 4). The transfer waits for 0 and 0. The cure, with the senders still stopped: start the standing
  unit by step 7, to its second `healthy`; stop it by step 1; set a new `at` and write it down; take the copy page's
  points 1 to 3 again, and read this word again. Repeat it until the word reads 0 and 0.

  Stop in place of the cure where the line that opens with `status at_ms=` holds `paused=yes`, since a paused store
  claims no task. Stop too where a repeat lowers neither count. That is a bound of this page's choice, since a task can
  rest longer than a repeat takes. At either stop, and at one of points 6 and 7, `<root>` can serve as point 7 has it.

  The cure was played once in each of the 4, and the play waited on the document ahead of the second stop, for which
  there is no line. A task under the stopped process's lease rested about 28 s on (two rows). A repeat told by the word
  alone was not played, and neither were the two stops.
- **Any other end:** read it by the copy page's point 3, and come back to this point ahead of any start.

## 6. The root kept aside

`<root>` stays where it is, with its data directory at `<root>/var/tod/data` and its unit stopped. The entry says: "The
root aside stands outside `var/tod`". That holds of the fresh root's `var/tod`, and `<root>` stands outside it, since
`<new>` is another directory. A copy aside in `var/tod` beside an absent `data` is an entry that no start makes, and a
configured start beside it ends at status 1 (row 2).

- **Its place and its user.** The launch's file says: "So a deployment keeps a root aside below a home, or under
  another user, before a configured service starts." The copies of points 4 and 5 stand beside `<data>` and hold its
  bytes, so this page asks the same for them. Where `<root>` stands below no home and under the service's user, what
  changes its user: no line.
- **What keeps the standing unit off at a boot:** no line, as "Which root serves" of the copy page has it.

Read both in the deployment's record, and stop where it does not say. Take neither act yet: point 8 opens with them,
since a start refuses a root of another user and the standing unit can have to serve at point 7.

## 7. The compare of each sender's acknowledged ids

**No line, and a stop.** The compare is of the ids that each sender holds as acknowledged, and of those whose answer it
did not read, with the keys that the standing root holds. No landed line prints a key or reads a sender's record. Stop
here: send nothing again, and take no first configured start.

Where a root is to serve meanwhile, start the standing unit by step 7, as the copy page's point 3 ends, with the new
unit still held off. What starts its senders again: no line. Read it in the deployment's record. That root then takes
in and handles anew, so begin this page again at "Set the names" ahead of a later transfer.

Points 8 and 9 are typed behind that compare alone. Played: without it, 3 answers that a sender had not read were 3
second tasks, in each of 3 plays. With it, or with no answer unread, there were 0 in 11.

## 8. The first configured start

Take this point only where the deployment's record holds the good ends of points 1 to 6 and the compare of point 7, and
where `<root>` was not started since. First take the two acts of point 6, and read each as done, as the record names
both. Stop where it does not hold.

Run the command below that sets the names for `<new>` once ahead of the start. It ends at status 1 with its `realpath`
line (played). At status 0 a root stands in `<new>` already, so `<new>` is not fresh: stop. Then run the commands of
step 7 for the new unit, with the names set again behind the start:

    from=$(date '+%F %T') && echo "$from" && systemctl start <the new unit>

Write the time down. `systemctl start` ended at status 0 at a refused start too (played), so its status says nothing of
the start. Then set the names for `<new>`:

    data=$(realpath -e "<new>/var/tod/data") && at=$(date -u +%Y%m%dT%H%M%SZ) && test -d "$data/records" && echo "$data $at"

- **Good end:** status 0 with one line, the path below `<new>` and the time. Write both down. From here on `data` names
  the fresh root: set it again ahead of any act on `<root>` or on a copy of it.
- **Status 1 with `realpath: <new>/var/tod/data: No such file or directory`:** no data directory stands there. Behind
  the start, read the lines of this start and `systemctl show -p MainPID <the new unit>`, as step 7 has both. With an
  id above 0 and no refusal the start is under way: set the names again. Otherwise the start was refused or never ran:
  go on as at a refused start below.
- **Any other end:** the path is wrong; correct it and run the command again.

Then take the two reads of step 7:

    : "${data:?}" && cat "${data%/*}/health.json"
    systemctl show -p MainPID <the new unit>

Good end: started healthy, as step 7 has it, with the second reading a minute behind the first. Step 7 says what each
other reading means. At the reason `gate` it leaves the unit as it runs.

**A refused start.** Take step 1 on the new unit, and find the line in "The refusal lines". At a line that is not there
do what step 7 says. A start that is refused behind the making of the data directory leaves `<new>` a configured root
with the cap of that start (`build`, `crates/tod/src/serve/setup.rs`). No row stands for a further start on it, so a
later try takes another `<new>` from point 1. While no body was sent to `<new>`, `<root>` can serve as point 7 has it,
with the two acts of point 6 taken back: "An unconfigured start still serves the root kept aside." (the entry).

## 9. The senders' turn

**No line** binds a sender or starts one. A configured service is bound only to feeds whose bodies it handles: "a
bundle or an empty delivery of the feed `dst` goes under `triage`, every other accepted body under `intake`" (the
entry), where it is held and gets no task. Read in the deployment's record each feed, what the service does with its
bodies, and what starts its sender. Keep a sender off where the record does not say.

**From the first body sent to `<new>` on, a start of the standing unit is no way back by this page.** That way is a
page of its own, where the list of `README.md` holds it.

- **A sender's own bounded set** may go to `<new>` more than once, since a repeat is folded inside one root (played,
  120 of 120, with the first sending at rest).
- **Nothing that the standing root holds** goes to `<new>` without point 7, since there it is a second task with a
  charge of its own (played, 60 of 60 in four rows).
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
  then none for about 5 minutes. In the one row played, with the working places kept empty, that was no stuck service:
  65 of 65 tasks were done by 547 s, none lost and none charged twice. Behind eight grants with no step the rest
  "doubles to its ceiling" (the launch's file). The line alone does not tell this wait from a fault of the provider,
  which prints it too (`Cause::word`, `crates/tod/src/peer/mod.rs`).

      tod peer: task <id> ended with no result: call-recover

- **Alerts** are read beside a running service at the operator's endpoint. Its command: no line. The deployment's
  record names what calls it.

## The refusal lines

Each of these lines ends the process of a start at status 1. Read it in the journal, by "The lines of this start" of
step 7. `<root>` and `<data>` in a line are those of the unit that was refused, and step 1 is taken on that unit.

| | The line | It means | Act |
|---|---|---|---|
| 1 | `tod serve: stores: <data>/records: the root holds intake alone, and a configured service needs a fresh root` | a configured start on a standing root, or on a copy of one | step 1; where the unit is that of `<root>`, the act below; this page from "Set the names" and its point 1 |
| 2 | `tod serve: stores: <root>/var/tod/data-aside-<time>: an entry that no start makes, beside an absent data` | a configured start beside a copy aside and no `data` | step 1; point 6, as below |
| 3 | `tod serve: stores: <data>/records: TOD_SPEND_CAP is unset or differs from the stored triage cap, <cap>` | a start with no configuration, or under another cap, on a configured root | step 1; the root serves under its first cap alone, `<cap>`; the page of the way back, where the list of `README.md` holds it |
| 4 | `tod serve: agent: <NAME>: absent`, the same with `outside its form`, and `tod serve: agent: the feature agent: absent from this build` | a name of the nine, or the build | step 1; the unit's lines for the name, or its program, by point 1; then as below |

- **Row 1** (`capped`, `crates/tod/src/serve/wire.rs`). Where the refused unit is that of `<root>`, no standing unit
  runs. What takes the names out of its lines: no line. Read it in the deployment's record, and start the unit by step
  7 ahead of this page. A build of a higher form level has raised the record store ahead of this refusal (`open_on`,
  `crates/tod/src/stores.rs`), and `a-first-start-that-raises-the-record-store.md` says which builds then serve it.
  Played, two plays alike, under a unit with a restart policy: status 0 at `systemctl start`, the line five times in
  the journal, the unit `failed` 6 s on, and `health.json` at `unhealthy` with the reason `stores`.
- **Row 2** (`set_up_named`, `crates/tod/src/serve/setup.rs`). The line names any entry of that kind, and a start with
  no configuration prints it too. Move nothing and remove nothing there. A `<new>` refused so is not fresh: take
  another by point 1. At `<root>` itself, stop. Played, two plays: five starts at status 1 with the line, and the unit
  `failed`.
- **Row 3** (`capped`). Set `TOD_SPEND_CAP` to `<cap>` with the other names in the unit's lines, by point 1, and start
  it by step 7. Where the line holds `unread` for `<cap>`, stop. Played: a start at status 1 with the line, 8 of 8 and
  26 of 26.
- **Row 4** (`crates/tod/src/serve/agent.rs`) is read in the code and in the names' file, and was not played. Behind
  the cure take point 8 again for the new unit. Where the refused unit is that of `<root>`, take the names out and
  start it, as at row 1. A line that names `TOD_PROJECTS` is of the file on that name (point 1). A start refused so
  touches no path, so a `health.json` that stands is of an earlier start.

## Cleanup

The points leave the copies of points 4 and 5 and the root kept aside. "Cleanup after recovery" of the first procedure
keeps and removes a copy, a discarded one too, on the recorded word of whoever owns the deployment. Its command builds
the name from `data`, so set `data` for `<root>` first. This page removes nothing of `<data>`.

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
boot.
