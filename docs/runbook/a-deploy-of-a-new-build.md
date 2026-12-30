# A deploy of a new build

## The state

A unit serves `<root>` by one build of `tod`, *the running build*, and is to serve the same root by another, *the new
build*. The root and the unit's configuration stay as they are. Or the new build serves, and the deployment wants the
running build of before again: set the names, and go to point 9.

`<running tod>` and `<new tod>` are the absolute paths of the two programs. *The document* is the answer of
`GET /v1/health`, which the front alone hands on. The deployment's record names the command that asks it (not played).
`README.md` says how to read `<root>`, `<data>`, `<unit>`, *status* and *stop*. *The first procedure* is
`a-start-refused-by-the-word-rows.md`, and *step N* a step of it. *The copy page* is `a-copy-of-the-data-directory.md`,
and *the page of the raise* `a-first-start-that-raises-the-record-store.md`.

## Set the names

    data=$(realpath -e "<root>/var/tod/data") && at=$(date -u +%Y%m%dT%H%M%SZ) && test -d "$data/records" && echo "$data $at"

Good end: status 0 with one line, the path and the time. Write both down. "Set the names" of the first procedure says
what to do at any other end, in a new shell and where the host restarted.

## 1. The front first

Take this point where the new build speaks a form that the running front does not know. The decision file of the
change says so, as `docs/decisions/667-the-reports-read-answers-in-pages-each-with-the-totals-at-it.md` does. Else go to
point 2. The three acts are not played.

1. Roll the front out while the host still serves by the running build. The act is the deployment's own.
2. Read in the deployment's record that no copy of the earlier front answers any more. That is the sign.
3. Read the document through the new front. Good end: status 200 with `"status":"healthy"`. At a 502 with no body the
   front does not reach the host: take the earlier front back, and stop. The host serves on meanwhile.

## 2. Ahead of the end

Take these acts in order, while the service runs. A stop here leaves the service as it runs.

**The unit as it is.** Write what this prints into the deployment's record:

    systemctl show -p ExecStart,WorkingDirectory,Environment,EnvironmentFiles,KillMode,TimeoutStopUSec,NeedDaemonReload <unit>

Good end: status 0, with `path=<running tod>` on the line `ExecStart=`, `<root>` behind `WorkingDirectory=` and
`NeedDaemonReload=no`. At `NeedDaemonReload=yes` a file of the unit changed since the manager read it: stop.

**The two builds:**

    <running tod> version
    <new tod> version

Good end: status 0 twice, each time with one line such as
`version build=0.1.0 form_level=3 records_layout=4 spool_layout=1`. Write both down, and compare the last three numbers:

- **All three are equal:** point 4 is the deployment's choice, and point 9 needs no copy.
- **`form_level` or `records_layout` is higher in the new build:** its first start raises the record store, and the
  running build then refuses that store. Point 4 is owed. For the levels 2 and 3 take the page of the raise in the place
  of points 4, 5 and 9.
- **One of the two is lower in the new build, or `spool_layout` differs:** the new build refuses this root. Stop.

**The front's names.** Beside a running service `tod status`, `tod pause` and `tod resume` go through the front that
three names give for this root (`named`, `crates/tod/src/forward.rs`). Take the values from the deployment's record:

    export TOD_FRONT_FOR="${data:?}" TOD_FRONT="https://<the front's address>" TOD_FRONT_REGION="<the front's region>"
    tod status "$data"

Good end: status 0 with a first line that opens with `status at_ms=` and holds `paused=no` (not played). Keep the lines.
Where none opens with `spend source=`, this service makes no provider call: leave out the room, the pause, the sign and
each `tod resume` of this page, and go to point 3.

- **`paused=yes`:** someone else said a pause. Stop, and leave its end to whoever said it.
- **Status 3 with `another process holds the root, and no front is named for it`:** one of the three names is absent or
  out of its form. Correct it. A deployment with no front can say no pause beside the service: read "What an end without
  the sign costs" below, and go to point 3.
- **Status 1 or 3 with any other line:** the front was not reached, or it refused. Stop.

**The room.** On each `spend` line take `settled_billionths` and `reserved_billionths` from `cap_billionths`. Good end:
what is left holds three reservations of a call. One was 17,396 billionths in the play. With less, a call that is cut
can leave the project no room for a further one: wait until its `source` line reads `pending=0`.

**The pause:**

    tod pause "$data"

Good end: status 0 with `paused=yes` (not played through a front). Write its `paused_at_ms` down. At any other end run
`tod status "$data"`: its first line says whether the pause stands.

**The sign.** Read the document until one answer holds both `"paused":true` and `"leases_held":0`. Then no session is at
work. A call in flight ends within 45 s (`DEADLINE_MS`, `crates/tod/src/serve/agent.rs`), so allow 60 s.

- `tod status` prints `paused=yes` at once, ahead of the call's end. That alone is no sign.
- `health.json` beside `<data>` holds neither member (`HealthFile::line`, `crates/tod/src/serve/health.rs`).
- Where nothing reads the document, run `tod status "$data"` until it prints `paused=yes` and `reserved_billionths=0` on
  each `spend` line: no call is in flight then. A figure that stays above 0 for 60 s behind the pause is of a call that
  an earlier kill cut, and the document alone decides.
- At any other end say `tod resume "$data"`, and stop.

**What an end without the sign costs,** while a session's call is in flight (each played once):

- *A stop at `KillMode=mixed`* waits for the call, up to 45 s. The call is charged what it cost.
- *A stop at `KillMode=control-group`,* the manager's default, ends the call too. Its whole reservation is charged, also
  where the provider has answered already.
- *A kill:* the whole reservation is charged (point 7).

In each of the three the next start runs that session anew, and its project pays the session's calls twice. A pause cuts
a session too: the call in flight ends, the next one is refused, and the journal holds
`tod peer: task <id> ended with no result: call-denied`. So pause in a minute in which each `spend` line reads
`reserved_billionths=0`. A call that reaches its 45 s is charged whole with a pause or without, and that line then ends
with `call-recover`.

## 3. When to stop, and the stop

**Behind a long feed,** once it has ended, write the blob store's pages to the volume while the service still runs:

    sync -f "${data:?}/blobs"

Good end: status 0 with no line. Say the stop right behind it. The command took about 24 s for 1.2 GB on one host, and
the service answered posts and the document meanwhile. Where it ends in under 5 s behind a long feed, run it once more:
the service can have begun to copy its log in that second. Behind a short feed or none, leave it out.

Without it, a start right behind the stop waits for the same pages with the service down: about 20 s behind a stop and
about 28 s behind a kill on that host. That wait is the write of the pages and no fault.

**The stop.** Take step 1. Good end: status 0, then `MainPID=0` with `ActiveState=inactive`. The stop took under 0.1 s
behind the `sync`. A quiet service with some tens of MB in its log took about 13 s, whatever was synced ahead. The manager
kills the service at `TimeoutStopUSec`: 60 s in the plays, 90 s where the unit sets none.

At `ActiveState=failed` the service ended by itself or was killed. Read its lines by the second command of step 2, with
the `pid` of `health.json`. At a line that opens with `tod serve: ` and is no start line, stop. With none, go on: point 7
says what a kill leaves.

## 4. The copy

Take this point where point 2 says that it is owed, or where whoever owns the deployment asks for a copy. Else go to
point 5.

Take points 1 to 3 of the copy page with the names set above. Good end: its read back at status 0 with no line, and its
closing word, by `<running tod>`, at status 0. The start behind that word is point 5 here. Write beside the copy that the
pause in it is this page's own.

## 5. The program and the start

1. Change the unit's program to `<new tod>`. The act is the deployment's own. Then run `systemctl daemon-reload`.
2. Read what the manager will start:

       systemctl show -p ExecStart,NeedDaemonReload <unit>

   Good end: `path=<new tod>` with `NeedDaemonReload=no`, and `<new tod> version` prints the new build's line of point 2.
   At any other end start nothing, and change it again.
3. Start the unit by step 7. Good end: started healthy. `health.json` and the one line of a good start read so:

       {"v":1,"status":"healthy","reason":null,"at_ms":1798621283471,"started_at_ms":1798621283315,"pid":2888180,"mode":"shadow","region":"r1"}
       tod serve: started on 127.0.0.1:18443

At a refused start take step 1, so that no restart policy starts the unit again, and read the line. No post is lost
meanwhile: the front answers 502, and a sender sends again what no 202 or 400 answered.

| The line holds | Go to |
|---|---|
| `are not of one life`, `behind a frame that fails`, `stands past the last position` or `as it was written` | the first procedure, from its start |
| `is newer than this binary's` | the unit starts an earlier build: act 1; else point 6 of the page of the raise |
| `TOD_PROJECTS` | "The refusals" of `a-configured-root-gains-projects.md` |
| `tod serve: agent: ` or `TOD_SPEND_CAP` | "The refusal lines" of `a-first-configured-start-on-a-fresh-root.md` |
| any other text | "The line of a refusal" of step 5 |

## 6. Behind the start

1. Run `tod status "$data"`, with the three names of point 2 set. Good end: status 0 (not played through a front). The
   first line holds `paused=yes` with the `paused_at_ms` of point 2, and `alert kind=pause subject=store` belongs to it. The
   `store` line holds the new build's `form_level` and `records_layout`. Each `spool` line holds `range=open` and
   `append_failure_kind=-`, and each `spend` line its figures of the sign. At any other end leave the pause, and stop.
2. Run `tod resume "$data"`. Good end: status 0 with `paused=no` (not played through a front). A session that the pause cut
   starts again once its lease has run out, 15 s behind the resume in the play.
3. Run `tod status "$data"` once more. Good end: no line `alert kind=pause`, and a `pending` that falls on each source line
   but `source=intake`, which keeps the held bodies of a configured root.
4. Where the host was booted for this deploy, run `ss -ltn`. Good end: the service's own listener, at the address of its
   start line, is the only row on an address other than `127.0.0.1` and `[::1]`. Another row, such as a remote shell that
   the boot started, is not of the deployment: tell whoever owns the host.

The deploy ends here. `tod check` is no step of a deploy that goes well, since it needs a stopped root: beside the service
it ends at status 3 with `tod check: the root is not stopped: another process holds its lease`. On a stopped root
`tod check "${data:?}"` ends at status 0 with one line that opens with `check records=whole` and holds `serves=1`. Step 6
says what its other ends mean.

## 7. Behind a kill inside a call

A kill of the service or a loss of the host can fall into a session's call. Its sign is a `spend` line of `tod status` with
`reserved_billionths` above 0 while no session is at work: the cut call's reservation. The line does not tell its age.
What the next start does goes by the time since that call *began*, and not since the kill (each row played once):

| The start comes | The bundle runs anew | The reservation |
|---|---|---|
| under 30 s behind the call's begin | once the 30 s are over | stays on the `spend` line |
| from 30 s to under 60 s | at once | stays on the `spend` line |
| from 60 s on | at once | is charged whole by that run |

A reservation that stays is charged whole by the first run that begins 60 s or more behind the call's begin and is of the
same bundle, or of its project once that bundle is done. So a kill 40 s into a call is settled from 20 s behind the kill on.

Type nothing for it, and hold no start back: the call is charged whole in each row. Let the restart policy start the unit,
or start it by step 7. Until the charge, the reservation takes room in that project's share. A call that finds no room is
denied, and `alert kind=budget subject=<scope>` names the scope of that `spend` line.

## 8. What a reader of the reports does

A reader of `GET /v1/reports` reads on across the change by these rules (not played):

- **It goes by `next` alone.** A page with a `next` has a further one, however few lines it holds.
- **`"cost_billionths":null` is no figure,** and no cost of 0. A line newer than about 12 s can read so. The reader leaves
  it out of a sum, and asks for the same page again behind 10 s or more.
- **Behind a 502** it asks again. Where the 502 comes back, it names a smaller `limit`.
- **It names a `limit` or a `cursor` only once the new host serves.** A host of a build ahead of the pages answers such a
  query with 403 and no list.

## 9. The way back

Take this point where the running build of point 2, *the earlier build*, is to serve again.

**Where the three numbers of point 2 are equal,** it serves the same root on, and nothing is lost:

1. Where the new build serves, take the pause and the sign of point 2, and then point 3. Where its start was refused, take
   step 1 alone.
2. Run one status word of the new build on the stopped root:

       env -u TOD_FRONT_FOR <new tod> status "${data:?}"

   Good end: status 0. An `unread` above 0 on a `spool` line is as it should be behind a stop under a feed: each answered
   post stands in the spool, and the next start takes it in. At any other end start no build, and read the line by "The
   line of a refusal" of step 5.
3. Take acts 1 and 2 of point 5 with `<running tod>` in the place of `<new tod>`.
4. Start the unit by step 7. Good end: started healthy.
5. Take acts 1 to 3 of point 6.
6. Take the front back last, where point 1 was taken. An earlier front ahead of the new host drops a reader's query, and
   that reader reads the first page again and again. Where you cannot hold that order, stop such readers first.

**Where one of them differs,** the first start of the new build has raised the store, also a refused one. The way back is
the copy of point 4, and everything since that copy is lost. For the levels 2 and 3 take point 7 of the page of the raise.
For any other pair no page has a way back: stop, and hand both `version` lines over.

## Cleanup

Keep the earlier build's program at its path until whoever owns the deployment records that no way back is wanted.
"Cleanup after recovery" of the first procedure keeps and removes the copy of point 4.

## What was measured

*Played* on 30 December 2026 at `3c2d01023`, one run a row and no bound: one host (aarch64, XFS, systemd 252), a unit of the
user's manager, a root with one project. A test program ran the service's library entry with the feature `agent`, a
stand-in for the provider and a test agent of two calls. The words on the stopped root were the release build's. A test
client stood in the front's place, so no `tod` word went through a front.

- **The points 2, 3, 5 and 6, and point 9 back,** with one build under two paths: each typed act at its good end, and each
  of 13 bundles posted in the play with one report line.
- **The sign.** A pause fell 3 s into a call of 12 s. For the 9 s that were left the document held `"paused":false` and
  `"leases_held":1`, and the word `paused=yes` and `reserved_billionths=17396`. Then both reads gave the sign.
- **A stop inside a call:** 8.1 s and a charge of 41 at `KillMode=mixed`, 0.1 s and 17,396 at `KillMode=control-group`.
- **A kill inside a call,** 4 s in with a start at once, 40 s in, and 4 s in with a start 61 s behind the begin: the rows
  of point 7.
- **The figures of point 3** are of another play, at `728c10efe547` on one host, with no session at work.

**Not played:** a front, its rollout and its way back; two builds that differ; a real provider or agent; a reader of the
reports; a boot; the system's manager; a refused start; `failed` behind a stop.
