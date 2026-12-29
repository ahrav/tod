# A first configured start on a fresh root

## The state

*The standing unit* serves `<root>` with none of the nine names of
`docs/decisions/550-the-agent-s-names-the-construction-site-and-its-working-figu.md` (*the names' file*) set in its
environment. A *configured* unit, one with any of them set, is to serve in its place. Or a start ended at status 1 with
a line of "The refusal lines" below: begin there.

A root is configured or it is not, from its first start on. A configured start refuses a root that holds the source
`intake` alone, and it makes a fresh root with the sources `triage` and `intake`. So *the new unit* is to serve
`<new>`, a fresh directory, and `<root>` is kept aside. **Point 7 is a stop that no landed line passes.** Read it ahead
of point 2.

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

**The directory.** `<new>` is the directory of the copy page's point 4: it stands, holds no `var`, is on XFS and has
the owner and the modes that that point asks for, by the reads that it gives. Its place counts too, since "a start does
not refuse a root for its place" (a limit of the directories' file): a root below a home, or under `/run`, `/tmp`,
`/var/tmp`, `/dev/shm` or `/dev/mqueue`, starts no session. Take a `<new>` outside each of them.

    new=$(realpath -e "<new>") && test -d "$new" && echo "$new"

Good end: status 0 with the path. Check, as that point says, that the printed `new` lies outside `data`: it neither
equals the recorded path nor begins with that path followed by `/`. At any other end, and where you cannot tell, stop.

Take no `mkdir`, no mark and no copy of that point. The first configured start makes `<new>/var/tod/data` itself (point
8), and a root made by a copy holds `intake` alone, which a configured start refuses (row 1 of "The refusal lines").

**The unit.** This command prints the path that `new` holds behind `WorkingDirectory=`. At anything else, stop:

    systemctl show -p WorkingDirectory <the new unit>

Then take step 1 on the new unit to its good end, ahead of its first start, and hold off whatever starts it until point
8.

**The nine names:** no line gives the unit's own lines for them. The table of the names' file holds each name with its
form and says which are needed. Read the unit's lines in the deployment's record against it, and stop where the record
does not hold them. `TOD_SPEND_CAP` is the cap in billionths of a dollar, and "a root keeps the cap of its first
configured start" (the entry). Set no `TOD_PROJECTS` by this page: that tenth name and its refusals stand in
`docs/decisions/605-a-project-is-a-scope-and-a-source-cursor-below-the-triage-ro.md`.

**The host's readings.** By the launch's file, issue 533 asks for its lines DH-2 to DH-7 to be read on a scratch root
ahead of the first session of a real program. No line here reads them. Where `TOD_AGENT` names a real program, find
their results in the deployment's record, and stop where it does not hold them.

## 2. The senders stopped, and the drain

**The senders:** no line stops one. Read in the deployment's record the name of each sender and what stops it, and stop
each of them. Stop where the record does not say, with the standing unit left as it runs.

**The drain.** The entry says: "With its senders stopped, the drain has ended where the health document reads `unread`
0 and `pending` 0 for `intake`." The command that reads the document: no line. Where the deployment's record names what
reads it, wait for 0 and 0 there. Otherwise go on: point 5 is the typed read.

Beside the running service the word is no read of the drain. It ends at status 3 with this line, which is no fault here
(played; `UNNAMED`, `crates/tod/src/forward.rs`):

    tod status: another process holds the root, and no front is named for it

## 3. The stop

Take the reads that the copy page's point 1 gives ahead of a stop. Then take step 1 on the standing unit, as it stands.
Good end: status 0, then `MainPID=0` with `ActiveState=inactive`. Step 1 says what its other ends mean.

## 4. The copy and the read back

Take the copy page's points 1 to 3 as they stand, ahead of every word of `tod`. Good end: the good ends of its points 1
and 2, and its read back at status 0 with no line. The copy page says what the other ends mean, and that these ends
judge no copy. A read back at status 1 with a line `Only in ...` discards the copy: take it again as that page says,
with a new `at` (played twice).

The word that closes the taking there is the read of point 5 here. Behind its status 0 the copy page starts the unit.
Start nothing here.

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

  The cure was played once in each of the 4, and the play waited on the document ahead of the second stop, for which
  there is no line. A task under the stopped process's lease rested about 28 s on (two rows). A repeat told by the word
  alone was not played.
- **Any other end:** read it by the copy page's point 3.

## 6. The root kept aside

`<root>` stays where it is, with its data directory at `<root>/var/tod/data` and its unit stopped. The entry says: "The
root aside stands outside `var/tod`". What holds is outside the fresh root's `var/tod`, and `<root>` stands there,
since `<new>` is another directory. A copy aside in `var/tod` beside an absent `data` is an entry that no start makes,
and a configured start beside it ends at status 1 (row 2 of "The refusal lines").

- **Its place and its user.** The launch's file says: "So a deployment keeps a root aside below a home, or under
  another user, before a configured service starts." Its ground is that a session can read every other file that the
  service's user can read, and the copies of points 4 and 5, which stand beside `<data>`, are such files too. Where
  `<root>` stands below no home and under the service's user, what changes its user: no line.
- **What keeps the standing unit off at a boot:** no line, as "Which root serves" of the copy page has it.

Read both in the deployment's record, and stop where it does not say.

## 7. The compare of each sender's acknowledged ids

**No line, and a stop.** No landed line prints a key of the standing root or reads a sender's record, so no command
here compares the ids that each sender holds as acknowledged with that root's keys. Stop here: send nothing again, and
take no first configured start.

Where a root is to serve meanwhile, start the standing unit by step 7, as the copy page's point 3 ends. That root then
takes in and handles anew, so begin this page again at "Set the names" ahead of a later transfer.

Points 8 and 9 are typed behind that compare alone. Played: without it, 3 answers that a sender had not read were 3
second tasks, in each of 3 plays. With it, or with no answer unread, there were 0 in 11.

## 8. The first configured start

Take this point only where the deployment's record holds the good ends of points 1 to 6 and the compare of point 7. The
commands are those of step 7 for the new unit, with the names set behind the start:

    from=$(date '+%F %T') && echo "$from" && systemctl start <the new unit>

Write the time down. `systemctl start` ended at status 0 at a refused start too (played), so its status says nothing of
the start. Then set the names for `<new>`:

    data=$(realpath -e "<new>/var/tod/data") && at=$(date -u +%Y%m%dT%H%M%SZ) && test -d "$data/records" && echo "$data $at"

- **Good end:** status 0 with one line, the path below `<new>` and the time. Write both down. From here on `data` names
  the fresh root.
- **Status 1 with `realpath: <new>/var/tod/data: No such file or directory`:** no data directory stands there. Ahead of
  the start the command ends so (played), which is why it stands behind it. Behind the start, that start is still
  making the directory or was refused. Read its lines as step 7 does, and where they hold no refusal set the names
  again:

      journalctl -r -o cat --since "${from:?}" -u <the new unit>

- **Any other end:** the path is wrong; correct it and run the command again.

Then take the two reads of step 7:

    : "${data:?}" && cat "${data%/*}/health.json"
    systemctl show -p MainPID <the new unit>

Good end: started healthy, as step 7 has it, with the second reading a minute behind the first. Step 7 says what each
other reading means. Read the line of a refused start in "The refusal lines", and at a line that is not there do what
step 7 says.

A start that is refused behind the making of the data directory leaves `<new>` a configured root with the cap of that
start (`build`, `crates/tod/src/serve/setup.rs`), and a later start under another cap ends at row 3.

## 9. The senders' turn

**No line** binds a sender or starts one. A configured service is bound only to feeds whose bodies it handles: "a
bundle or an empty delivery of the feed `dst` goes under `triage`, every other accepted body under `intake`" (the
entry), where it is held and gets no task. Read in the deployment's record each feed, what the service does with its
bodies, and what starts its sender. Keep a sender off where the record does not say.

- **A sender's own bounded set** may go to `<new>` more than once, since a repeat is folded inside one root (played,
  120 of 120, with the first sending at rest).
- **Nothing that the standing root holds** goes to `<new>` without point 7, since there it is a second task with a
  charge of its own (played, 60 of 60 in four rows).
- **The units of a region.** A set sent again met about 32 calls a region in one window of 105 s (`WINDOW_MS`,
  `crates/tod/src/serve/agent.rs`), at `TOD_REGION_UNITS` of 100,000 with two regions, and the sessions past them ended
  with no result (played, one row: one host, one setting and one size of a call; no bound).

## 10. Reading a configured root

This section holds no step.

- **A drain** is read on the row `triage` of the document of the running service. The word on a stopped root is no such
  read: on 15 of 216 stops of one timing it read drained with a bundle undone.
- **The row `intake`** reads `busy` with `pending` above 0 for good once a body of another feed is held (played, two
  rows: `intake` `busy` at `pending` 5 beside `triage` `quiet` at 0). The entry's Limits say of its `old_work`: "On a
  configured service the row `intake` of the health document reads `old_work` `true` from the time a held event is
  older than that cursor's bound, and keeps it, since the event stays pending. No old-work alert is raised for `intake`
  there." The document's `status` does not follow `old_work` (2,234 of 2,234 documents of one outside measurement at
  `c68eefe9b67e`).
- **What the service starts:** "each grant of a task of the source `triage` starts one `tod peer`, whose course hosts
  at most one session" (the launch's file). The entry's "So a configured service starts no session and makes no
  provider call." held until that launch landed. A session now runs, and its provider calls are charged.
- **While tasks wait for a region's units,** `triage` reads `pending` above 0 with the document's `leases_held` at 0,
  and the health file reads `healthy`. The journal holds the line below for a task every 30 s for up to eight grants,
  then none for about 5 minutes. That is no stuck service: 65 of 65 tasks were done by 547 s, none lost and none
  charged twice (played, one row, with the working places kept empty).

      tod peer: task <id> ended with no result: call-recover

- **Alerts** are read beside a running service at the operator's endpoint. Its command: no line. The deployment's
  record names what calls it.

## The refusal lines

Each of these lines ends the process of a start at status 1. `systemctl start` can end at status 0 all the same, so
read the line in the journal, by "The lines of this start" of step 7. `<root>` and `<data>` in a line are those of the
unit that was refused, and step 1 is taken on that unit.

| | The line | It means | Act |
|---|---|---|---|
| 1 | `tod serve: stores: <data>/records: the root holds intake alone, and a configured service needs a fresh root` | a configured start on a standing root, or on a copy of one | step 1; this page from its point 1 |
| 2 | `tod serve: stores: <root>/var/tod/data-aside-<time>: an entry that no start makes, beside an absent data` | a configured start beside a copy aside and no `data` | step 1; point 6 |
| 3 | `tod serve: stores: <data>/records: TOD_SPEND_CAP is unset or differs from the stored triage cap, <cap>` | a start with no configuration, or under another cap, on a configured root | step 1; the root serves under its first cap alone, `<cap>`; the page of the way back, where the list of `README.md` holds it |
| 4 | `tod serve: agent: <NAME>: absent`, the same with `outside its form`, and `tod serve: agent: the feature agent: absent from this build` | a name of the nine, or the build | step 1; the unit's lines for the name, by point 1 |

- **Row 1** (`capped`, `crates/tod/src/serve/wire.rs`), under a unit with a restart policy: status 0 at `systemctl
  start`, the line five times in the journal, the unit `failed` 6 s on, and `health.json` at `unhealthy` with the
  reason `stores` (two plays alike).
- **Row 2** (`set_up_named`, `crates/tod/src/serve/setup.rs`): five starts at status 1 with the line, and the unit
  `failed` (two plays).
- **Row 3** (`capped`): a start at status 1 with the line, 8 of 8 and 26 of 26.
- **Row 4** (`judged`, `crates/tod/src/serve/agent.rs`) is read in the code and in the names' file, and was not played.
  Such a start is refused ahead of any path, so a `health.json` that stands is of an earlier start.

## Cleanup

The points leave the copies of points 4 and 5 and the root kept aside. "Cleanup after recovery" of the first procedure
keeps and removes a copy, a discarded one too, on the recorded word of whoever owns the deployment. This page removes
nothing of `<root>`.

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

*Measured outside the play:* the row on the document's `status` in point 10.

**Not played:** the page as worded; the compare by a landed word; a session's unit; a real provider, agent or sender;
the default build's binary as the standing service; the system's manager; a read of the holders with root's rights; a
boot.
