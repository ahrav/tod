# A deploy of a new build

## The state

A unit serves `<root>` by one build of `tod`, *the earlier build*, and is to serve the same root by *the new build*. The
root and the rest of the unit's configuration stay as they are. Or the unit was changed to the new build, and the earlier
one is to serve again: set the names, and go to point 9. Or a kill fell into a provider call: read point 7.

`<earlier tod>` and `<new tod>` are the paths of the two programs. A bare `tod` is the one that the unit starts at that
moment: type its path. *The document* is the answer of `GET /v1/health`, which the front alone hands on: the deployment's
record names the command that asks it. `README.md` says how to read `<root>`, `<data>`, `<unit>`, *status* and *stop*.
*Step N* is one of *the first procedure*, `a-start-refused-by-the-word-rows.md`. *The copy page* is
`a-copy-of-the-data-directory.md`, *the page of the raise* `a-first-start-that-raises-the-record-store.md`, *the first
start's page* `a-first-configured-start-on-a-fresh-root.md`, *the page of a gain* `a-configured-root-gains-projects.md`.

## Set the names

    data=$(realpath -e "<root>/var/tod/data") && at=$(date -u +%Y%m%dT%H%M%SZ) && test -d "$data/records" && echo "$data $at"

Good end: status 0 with one line, the path and the time. Write both down. "Set the names" of the first procedure has the
other ends. Where the host restarted between the stop of point 3 and the start of point 5, a pause of this page stands:
take step 1, discard a copy with no good end, and go on with point 4.

## 1. The front first

Take this point where, by the deployment's record, the new build speaks a form that the running front does not know, as
the change of `docs/decisions/667-the-reports-read-answers-in-pages-each-with-the-totals-at-it.md` does. Else go to point 2.

1. Roll the front out while the host still serves by the earlier build. The act is the deployment's own.
2. Read in the deployment's record that no copy of the earlier front answers any more. That is the sign.
3. Read the document through the new front. Good end: status 200 with the `status` that it held before. At any other
   answer, such as a 502 with no body where the front does not reach the host, take the earlier front back, and stop.

## 2. Ahead of the stop

**The unit.** At a stop in this point the service runs on. Write what this prints into the deployment's record:

    systemctl show -p ActiveState,MainPID,ExecStart,WorkingDirectory,Environment,EnvironmentFiles,KillMode,TimeoutStopUSec,NeedDaemonReload <unit>

Good end: status 0 with `ActiveState=active`, a `MainPID` above 0, `path=<earlier tod>` on the line `ExecStart=`,
`<root>` behind `WorkingDirectory=`, and `NeedDaemonReload=no`. At `NeedDaemonReload=yes` a file of the unit changed since
the manager read it: stop. At another `ActiveState` or at `MainPID=0` the service is down: say no word of `tod` on the
root, take the two builds and the record below, then step 1 with the read of the lines that point 3 has for `failed`, and
go to point 4.

**The two builds:**

    <earlier tod> version
    <new tod> version

Good end: status 0 twice, each time with one line such as
`version build=0.1.0 form_level=3 records_layout=4 spool_layout=1`. The change of point 5 leaves both files in place.
Write both lines down, and compare the three numbers behind `build=`:

- **All three are equal:** go on. The earlier build can serve this root again by point 9. The line prints no layout of the
  blob store: stop where the deployment's record of the new build says that it changes.
- **`form_level` is 2 in the earlier build and 3 in the new one:** the first start raises the record store for good. Leave
  this page here, with the service up, and take the page of the raise whole. Points 1 and 8 here hold beside it.
- **Any other pair:** the new build refuses this root, or no page has a way back from it. Stop, and hand both lines over.

**What the record holds.** Stop where it does not say these. Where point 5 changes the unit's file of a configured root:
"The host's readings" of point 1 of the first start's page for the new program. Where point 4 is to be taken: the reads that
the copy page's point 1 takes ahead of a stop, `syncfs` in `xfs_io` (step 3), and on a configured root what puts the copy
out of a session's reach.

**The front's names.** Beside a running service `tod status`, `tod pause` and `tod resume` go through the front that
three names give for this root (`named`, `crates/tod/src/forward.rs`). Take the values from the deployment's record:

    export TOD_FRONT_FOR="${data:?}" TOD_FRONT="https://<the front's address>" TOD_FRONT_REGION="<the front's region>"
    tod status "${data:?}"

Good end: status 0 with `paused=no` on the first line, and with `range=open` and `append_failure_kind=-` on each `spool`
line. At `range=low` or `ended` take `the-replacement-word.md` first. At another `append_failure_kind` stop.

- **`paused=yes`:** with a `paused_at_ms` that you wrote down the pause is this page's own: go on with the sign. Else
  someone else said it: stop, and leave its end to them.
- **Status 3 with `no front is named for it`:** one of the three names is absent or out of its form: correct it. Where the
  deployment has no front, say no pause, read "What a stop without the sign costs", and go to point 3.
- **Any other end:** stop.

**The room.** On each `spend` line take `settled_billionths` and `reserved_billionths` from `cap_billionths`. Good end:
what is left holds three reservations of a call. One is what a line reserves while one call is in flight, and was 17,396
billionths in the play. With less than two one cut call closes the project for good: say the pause only while that line
reserves nothing. Leave this read out where no line opens with `spend source=`: a build ahead of them can make calls too.

**The pause.** Say it while each `spend` line reads `reserved_billionths=0` or has stood unchanged for 60 s, or at the end
of a wait that you set. Inside a call it cuts that session: the call in flight ends, the next one is refused, and the
journal holds `tod peer: task <id> ended with no result: call-denied`.

    tod pause "${data:?}"

Good end: status 0 with `paused=yes`. Write its `paused_at_ms` down. At any other end run `tod status "${data:?}"`: at
`paused=yes` go on, at `paused=no` say the pause once more, and at `paused=no` again stop.

**The sign.** Read the document until one answer holds both `"paused":true` and `"leases_held":0`. Then no session is at
work. A call in flight ends within 47 s (`DEADLINE_MS`, `crates/tod/src/serve/agent.rs`; `REAP_MS`,
`crates/tod-model-cli/src/attempts.rs`), so allow 60 s. With no sign by then take act 2 of point 6, and stop.

- `tod status` prints `paused=yes` at once, ahead of the call's end, and `health.json` holds neither member
  (`HealthFile::line`, `crates/tod/src/serve/health.rs`). Neither is a sign by itself.
- Where nothing reads the document, run `tod status "${data:?}"` until it prints `paused=yes` and `reserved_billionths=0`
  on each `spend` line: no call is in flight then. A figure that still stands behind the 60 s is of a call that an earlier
  kill cut (point 7): go on then too, since no call lasts so long. Without `spend` lines the document alone is the sign,
  but where no line opens with `source=triage`: no call is made there, and `paused=yes` is enough.

**What a stop without the sign costs,** inside a session's call (each played once). At `KillMode=mixed` it waits for the
call, up to 47 s, and the call is charged what it cost; the journal's line then ends with `ended with no result: host`. At
`KillMode=control-group`, the manager's default, it ends the call too, and the whole reservation is charged, also where
the provider has answered already. A kill costs the same (point 7). In each case, and behind a pause that cut a session,
that session runs anew, and its project pays its calls twice. A call that reaches its own bound is charged whole.

## 3. When to stop, and the stop

**Behind a long feed,** or where you are not sure, write the blob store's pages to the volume while the service runs:

    sync -f "${data:?}/blobs"

Good end: status 0 with no line. Where it ends in under 5 s behind a long feed, run it once more: the service can have
begun to copy its log in that second. Then say the stop at once. At any other end take act 2 of point 6, and stop. The
command took about 24 s for 1.2 GB on one host, and posts were answered meanwhile. Without it a start right behind the
stop waits for those pages with the service down, about 20 s behind a stop and 28 s behind a kill there. That is no fault.

**The stop.** Take step 1. Good end: status 0, then `MainPID=0` with `ActiveState=inactive`. The stop took under 0.1 s
behind the `sync`. A quiet service with some tens of MB in its log took about 13 s, whatever was synced ahead, and a stop
inside a call at `KillMode=mixed` waits for that call. The manager kills the service at `TimeoutStopUSec`: 60 s in the
plays, 90 s where the unit sets none. At `ActiveState=failed` read its lines by the second command of step 2, with the
`pid` of `health.json`. Take a line that holds `tod serve: ` to the table of point 5, but for a start line and one with
`no session is launched`. With none, go on: point 7 says what a kill leaves.

## 4. The copy

Take this point where whoever owns the deployment asks for a copy, and else go to point 5. The page of the raise has its
own. Take points 1 to 3 of the copy page. Good end: its read back at status 0 with no line, and its closing word, by
`<earlier tod>`, at status 0. The start behind that word is point 5 here. Write beside the copy whether it holds the pause
of this page, and on a configured root take what point 10 of the first start's page asks of it ahead of point 5.

**Where the deploy is to wait,** at a bad end here or at acts 1 and 2 of point 5, the new build has not started. Take
those acts with `<earlier tod>`, step 7 and point 6. At a line of the first row of the table there take that row first.

## 5. The program and the start

1. Change the unit's program to `<new tod>`. The act is the deployment's own. Then run `systemctl daemon-reload`.
2. Run `systemctl show -p ExecStart,NeedDaemonReload <unit>`, which prints what the manager will start. Good end:
   `path=<new tod>` with `NeedDaemonReload=no`, and `<new tod> version` prints the new build's line of point 2. At any
   other end start nothing, and take act 1 again.
3. Start the unit by step 7. Good end: started healthy. `health.json` and the one line of a good start read so:

       {"v":1,"status":"healthy","reason":null,"at_ms":1798621283471,"started_at_ms":1798621283315,"pid":2888180,"mode":"shadow","region":"r1"}
       tod serve: started on 127.0.0.1:18443

At a refused start take step 1, so that no restart policy starts the unit again. Read the line by "The lines of this
start" of step 7, and take the first row that fits:

| The line holds | Go to |
|---|---|
| `are not of one life`, `behind a frame that fails`, `stands past the last position` or `as it was written` | the first procedure, from its start |
| `is newer than this binary's` | act 1: the unit starts another build than `<new tod>` |
| `TOD_PROJECTS` | "The refusals" of the page of a gain |
| `tod serve: agent: ` or `TOD_SPEND_CAP` | "The refusal lines" of the first start's page |
| any other text | "The line of a refusal" of step 5 |

On the page of a gain take no copy, and read `paused=yes` as this page's own. Behind a healthy start by one of these pages
come back to point 6. Where a cure is not at hand, or the start ended with no line, take point 9, but not at the first
row. Where `<earlier tod>` is refused there, stop. At each stop say that act 2 of point 6 lifts the pause of this page.

## 6. Behind the start

Where no pause of this page stands, act 1 reads `paused=no` and act 2 falls away. Set the front's names of point 2 first
where this shell lacks them. With no front acts 1 to 3 fall away, and started healthy is the last read.

1. Run `tod status "${data:?}"`. Good end: status 0 with `paused=yes` and the `paused_at_ms` of point 2, the line
   `alert kind=pause subject=store`, and the line `store form_level=<n> layout=<n>` with the new build's `form_level` and
   `records_layout`. The `spool` lines read as at point 2, and an `alert kind=pending` is of the pause. At a pause of
   someone else stop. At any other end go to point 9.
2. Run `tod resume "${data:?}"`. Good end: status 0 with `paused=no`. At any other end run `tod status "${data:?}"`: at
   `paused=yes` say the resume once more, and at `paused=yes` again stop, and hand over that the store is paused.
3. A minute on run `tod status "${data:?}"`, and once more 10 minutes behind it, the most that one session takes (`LIMITS`,
   `crates/tod/src/serve/run.rs`). Good end: no line `alert kind=pause`, and a `pending` at 0 or lower the second time on
   one source line or more, `source=intake` left out beside a `source=triage`. A cut session began again inside 25 s in six
   plays. Where none falls and no `alert` of the kind `budget` or `restarts` stands, go to point 9.
4. Where the host was booted for this deploy (not played), run `ss -ltn`. Good end: the service's own listener, at the
   address of its start line, is the only row on an address other than `127.0.0.1` and `[::1]`. Another row, such as a
   remote shell that the boot started, is not of the deployment: tell whoever owns the host.

The deploy ends here. `tod check` is no step of a deploy that goes well, since it needs a stopped root. There it ends at
status 0 with one line that opens with `check records=whole` and holds `serves=1` (step 6).

## 7. Behind a kill inside a call

A kill of the service or a loss of the host can fall into a session's call. Type nothing for it, and hold no start back:
the call is charged whole whenever the start comes. Let the restart policy start the unit, or start it by step 7, with its
look at the start limit where the unit reads `ActiveState=failed`.

Its sign is a `spend` line of `tod status` with `reserved_billionths` above 0 while the document reads `"leases_held":0`.
What a start does goes by the time since that call *began*, which no line tells (played once a row):

| The start comes | The bundle runs anew | The reservation |
|---|---|---|
| under 30 s behind the call's begin | once the lease is over, 30 s behind the begin at the latest | stays on the `spend` line |
| from 30 s to under 60 s | at once | stays on the `spend` line |
| from 60 s on | at once | is charged whole by that run |

A reservation that stays is charged by the first run that begins 60 s or more behind the call's begin and is of the same
bundle, or of its project once that bundle is done or cancelled. So a kill 40 s into a call is settled from 20 s behind
the kill on. The charge gives no room back: the sum moves to `settled_billionths`. A call that finds no room is denied, as
`alert kind=budget subject=<scope>` says with the scope of that `spend` line. `README.md` has the way on at that alert.

## 8. What a reader of the reports does

- **A reader of `GET /v1/reports` goes by `next` alone,** however few lines a page holds. No rule here was played.
- **`"cost_billionths":null` is no figure,** and no cost of 0. A line newer than the last scan of the costs reads so. The
  reader leaves it out of a sum, and asks for the same page again 10 s on, until `costs_at_ms` changed or its own time is up.
- **Behind a 502** it asks again: during the deploy that is the host's stop. Where it stays, name a smaller `limit`.
- **It names a `limit` or a `cursor` only once the new host serves.** A host of a build ahead of the pages answers such a
  query with 403 and no list.

## 9. The way back

**Where the three numbers of point 2 are equal and the root gained no project since the earlier build served it,** that
build serves the root on, and nothing is lost. Behind a gain point 1 of the page of a gain says which builds refuse the
root. In a new shell take "The two builds" of point 2 first.

1. Where the new build runs and answers, take point 2 from "The front's names" on, and then point 3. Where its start was
   refused, where it ends again and again, or where no answer or no sign comes inside 60 s, take step 1 at once, at the
   price of "What a stop without the sign costs".
2. Run one status word of the new build on the stopped root:

       env -u TOD_FRONT_FOR <new tod> status "${data:?}"

   Good end: status 0. An `unread` above 0 on a `spool` line is as it should be behind a stop under a feed: each answered
   post stands in the spool, and the next start takes it in. At any other end start no build, and read the line by "The
   line of a refusal" of step 5.
3. Take acts 1 to 3 of point 5 with `<earlier tod>` in the place of `<new tod>`.
4. Take acts 1 to 3 of point 6, with the earlier build's numbers. At a bad end there stop.
5. Take the front back last, where point 1 was taken. An earlier front that stands before the new host drops a reader's
   query, and that reader reads the first page again and again. Stop each reader that names a `limit` or a `cursor` first.

**Where `form_level` rose from 2 to 3,** count the store as raised from the first start of the new build on, also behind a
refused one. The way back is point 7 of the page of the raise: it lays a copy, and everything since that copy is lost.

## Cleanup

Keep the earlier build's program until whoever owns the deployment records that no way back is wanted, and the copy of
point 4 by "Cleanup after recovery" of the first procedure.

## What was measured

*Played* on 30 December 2026 at `3c2d01023`, one run a row and no bound: one host (aarch64, XFS, systemd 252), a unit of
the user's manager, a root with one project. A test program ran the service's library entry with the feature `agent`, a
stand-in for the provider and a test agent of two calls. A test client stood in the front's place. Points 2, 3, 5 and 6
and point 9 back, with one build under two paths, had each act at its good end but for a second read of act 3, and each
of 13 posted bundles one report line. So had a unit that was down at point 2, and a start refused at `TOD_PROJECTS` with
the way back behind it. The sign was read over a pause 3 s into a call of 12 s: for the 9 s that were left the document
held `"paused":false` and `"leases_held":1`, and the word `paused=yes` and `reserved_billionths=17396`. A stop inside a
call took 8.1 s and charged 41 at `KillMode=mixed`, and 0.1 s and 17,396 at `KillMode=control-group`. The figures of point
3 are of another play, at `728c10efe547` on one host, with no session at work, and five of the six in point 6 are too. Two
outside plays with such a client and program went from that build to `3c2d01023`: a stop 3 s into a call of 20 s took 17 s.

**Not played:** a word or a read through a front, its rollout and its way back; a real provider or agent; the system's
manager; each other row of the table in point 5; `failed` behind a stop.
