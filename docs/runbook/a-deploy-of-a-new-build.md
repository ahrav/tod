# A deploy of a new build

## The state

A unit serves `<root>` by one build of `tod`, *the earlier build*, and is to serve the same root by *the new build*. The
root and the rest of the unit's configuration stay as they are. Or the unit was changed to the new build, and the earlier
one is to serve again: set the names, and go to point 9. Or a kill fell into a provider call: read point 7.

`<earlier tod>` and `<new tod>` are the paths of the two programs. A bare `tod` is the one that the unit starts at that
moment: type its path in double quotes. *The document* is the answer of `GET /v1/health`, which the front alone hands on:
the deployment's record names the command that asks it. `README.md` says how to read `<root>`, `<data>`, `<unit>`, *status*
and *stop*. *Step N* is one of *the first procedure*, `a-start-refused-by-the-word-rows.md`. *The copy page* is
`a-copy-of-the-data-directory.md`, *the page of the raise* `a-first-start-that-raises-the-record-store.md`, *the first
start's page* `a-first-configured-start-on-a-fresh-root.md`, *the page of a gain* `a-configured-root-gains-projects.md`.

*This page's own pause* is the one whose `paused_at_ms` you wrote down at point 2, until act 2 of point 6 strikes it out.
Until then nobody else is to pause or resume this root: agree on it first. At each stop meanwhile hand over that it is paused.

## Set the names

    data=$(realpath -e "<root>/var/tod/data") && at=$(date -u +%Y%m%dT%H%M%SZ) && test -d "$data/records" && echo "$data $at"

Good end: status 0 with one line, the path and the time. Write both down. "Set the names" of the first procedure has the
other ends. Where the host restarted between the stop of point 3 and the start of point 5, a pause of this page stands:
take step 1, discard a copy with no good end, and go on with point 4.

## 1. The front first

Take this point where the deployment has a front and its record says that the new build speaks a form which that front does
not know, as the pages of the reports are one (decision file 667). Where the record does not say, stop. Else go to point 2.

1. Read the document, and write its `status` down. With no answer, stop. Then roll the front out while the host still
   serves by the earlier build. The act is the deployment's own.
2. Read in the deployment's record that no copy of the earlier front answers any more. Until it says so go no further.
3. Read the document through the new front. Good end: status 200 with the `status` of act 1. At any other answer, such as
   a 502 with no body where the front does not reach the host, take the earlier front back, and stop.

## 2. Ahead of the stop

**The unit.** At a stop in this point the service runs on. Write what this prints into the deployment's record:

    systemctl show -p ActiveState,MainPID,ExecStart,WorkingDirectory,Environment,EnvironmentFiles,KillMode,TimeoutStopUSec,NeedDaemonReload <unit>

Good end: status 0 with `ActiveState=active`, a `MainPID` above 0, `path=<earlier tod>` on the line `ExecStart=`,
`<root>` behind `WorkingDirectory=`, `TimeoutStopUSec` at `1min` or more, and `NeedDaemonReload=no`. Stop at a shorter time,
which can cut a call, and at `NeedDaemonReload=yes`, since a file of the unit changed. At `inactive` or `failed` with
`MainPID=0` the service is down: say no word of `tod`, take the two builds and the record below, then step 1 with the read
that point 3 has for `failed`, and go to point 4. At any other state than `active` wait for a settled read, or stop.

Where you go on, keep `Environment` beside that record as `<kept>`, a new file of mode 0600 with one entry a line. Good end:
status 0 with those lines: `(umask 077 && systemctl show -p Environment <unit> | tr ' ' '\n' | tee "<kept>")`.

**The two builds:**

    "<earlier tod>" version
    "<new tod>" version
    sha256sum "<earlier tod>" "<new tod>" "<each file of EnvironmentFiles=>"

Good end: status 0 three times, with lines such as `version build=0.1.0 form_level=3 records_layout=4 spool_layout=1`.
Write all down, and which file is absent at `ignore_errors=yes`: `EnvironmentFiles=` does not say what a file holds. Two
builds can print one line, and the digests tell them apart: stop where the two are equal, or where the deployment's record
names another one for a build. Compare `form_level`, `records_layout` and `spool_layout`:

- **All three are equal:** go on where the deployment's record says that the new build leaves the blob store's layout as it
  is, which no line prints. The earlier build can then serve this root again by point 9. Where it does not say so, stop.
- **`form_level` is 2 in the earlier build and 3 in the new one:** the first start raises the record store for good. Leave
  this page here, with the service up, and take the page of the raise whole. Points 1 and 8 here hold beside it.
- **Any other pair:** the new build refuses this root, or no page has a way back from it. Stop, and hand both lines over.

**What the record holds.** Stop where it does not say these. On a configured root whose unit's file point 5 changes: "The
host's readings" of point 1 of the first start's page for the new program. For point 4: the reads that the copy page's
point 1 takes ahead of a stop, `syncfs` in `xfs_io` (step 3), and what puts the copy out of a configured root's sessions.

**The front's names.** Beside a running service `tod status`, `tod pause` and `tod resume` go through the front that
three names give for this root (`named`, `crates/tod/src/forward.rs`). Take the values from the deployment's record:

    export TOD_FRONT_FOR="${data:?}" TOD_FRONT="https://<the front's address>" TOD_FRONT_REGION="<the front's region>"
    tod status "${data:?}"

Good end: status 0 with `paused=no` on the first line, and with `range=open` and `append_failure_kind=-` on each `spool` line.
Write down the lines `alert `, `spend ` and `spool `. At `range=low` or `ended` take `the-replacement-word.md` first.

- **`paused=yes`:** at this page's own pause go on with the sign. At another `paused_at_ms`, or with none written down,
  someone else said it: stop, and leave its end to them. Once it has ended, take the deploy up at "The unit" above, anew.
- **Status 3 with `no front is named for it`:** one of the three names is absent, out of its form or of another root: correct it. Where the
  deployment has no front, say no pause, read "What a stop without the sign costs", and go to point 3. Where the record does not say, stop.
- **Any other end,** another `append_failure_kind` among them: stop.

**The room.** On each `spend` line take `settled_billionths` and `reserved_billionths` from `cap_billionths`. Good end: what is
left holds what the calls that you want cost, the cut session's own among them, and two reservations of a call, the sum of
*The new cap* in `a-scope-at-its-cap.md`. With two reservations and a little more left, the cut call passed and the source closed two
calls later (29 outside plays). "The size of a share" of the page of a gain says how one is computed, and that
line reads one as `reserved_billionths` while a call is in flight. At less, or where you cannot tell, one cut call can close
that source until `tod spend cap` raises it (`a-scope-at-its-cap.md`), and a call can begin between a read and the pause: have
the source's senders hold, wait until its `source` line reads `pending=0`, and pause then. Behind the pause they send again.
Under an `alert kind=budget` its count falls behind a raised share alone: branch 5 of point 3 of `the-way-back-from-a-configured-root.md`.
Where they cannot, stop. Leave this out where no line opens with `spend source=`: a build ahead of them can make calls too.

**The pause.** Inside a call it cuts that session: the call in flight ends, the next one is refused, and the journal holds
`tod peer: task <id> ended with no result: call-denied`.

    tod pause "${data:?}"

Good end: status 0 with `paused=yes` and a `paused_at_ms` equal to the `at_ms` of the same line. With nobody else at the
root this word set that pause: write it down. At a lower one a pause stood already. There, and at any other end, run
`tod status "${data:?}"`. At `paused=yes` ask who else can have said it: where someone did, stop as at someone else's above;
where nobody did, write its `paused_at_ms` down and go on. At `paused=no` say the pause once more, and at a second one stop.

**The sign.** Read the document until one answer holds `"paused":true` and `"leases_held":0`. Then no session is at work. At
rest the first read does, about 0.1 s on. A call in flight ends within 47 s (`DEADLINE_MS`, `crates/tod/src/serve/agent.rs`;
`REAP_MS`, `crates/tod-model-cli/src/attempts.rs`): allow it 60 s. With no sign by then take act 2 of point 6, and stop. On
the way back leave the pause standing, and take step 1 at the price below.

- `paused=yes` of `tod status` is no sign by itself: it stands ahead of the call's end. `health.json` holds neither member.
- Where nothing reads the document, run `tod status "${data:?}"` until it prints `paused=yes` and `reserved_billionths=0` on
  each `spend` line: no call is in flight then. A figure that stands past the 60 s is of an earlier kill (point 7): go on too.
  With a line `source=triage` and no `spend` line the document alone tells the sign: `pending=1` on a `source` line, at
  `state=busy` or behind the pause at `state=paused`, is an undone bundle, in a call or not. Take the act of no sign. With
  neither, no call is made: `paused=yes` is enough.

**What a stop without the sign costs,** inside a session's call (played). At `KillMode=mixed` it waits for the call, up to 47 s,
and the call is charged what it cost; the journal's line then ends with `ended with no result: host`. At `control-group`, the
manager's default, it ends the call too: the whole reservation is charged, also where the provider has answered already, and the
cut session leaves no line in the service's journal. A kill ahead of the call's end costs the same at most (point 7), and so does a call
that reaches its own bound. In each case, and behind a pause that cut it, a new session pays for the calls that it makes beside those of
the cut one, unless the root holds a report on that failure by then, or the bundle a judgment of its own (`held` and `resend`,
`crates/tod/src/triage/course.rs`; read in the code).

## 3. When to stop, and the stop

**A quiet service needs no write ahead of its stop:** with 60 MB in its log it ended in 0.13 s and answered healthy 0.7 to 0.8 s
behind the start; a build from before files 677 and 682 took about 13 s to end. **Behind a long feed,** or where you are not
sure, write the blob store's pages to the volume while the service runs, by `sync -f "${data:?}/blobs"`. Good end: status 0 with
no line. Where it ends in under 5 s behind a long feed, run it once more: the service can have begun to copy its log in that
second. Then say the stop at once. At any other end take act 2 of point 6, and stop; on the way back stop with the pause
standing. On one host it took about 20 s for 1.3 GB, and the start behind it 1.5 to 3.0 s; said between the stop and the start
it takes as long. Without it a start waited about 20 s for those pages, behind a stop or a kill inside a copy: no fault.

**The stop.** Take step 1. Good end: status 0, then `MainPID=0` with `ActiveState=inactive`. A stop inside a call at
`KillMode=mixed` waits for it, up to 47 s. A post between this end and the start gets no answer: its sender sends it again. At
`ActiveState=failed` write down what `systemctl show -p Result,ExecMainPID,ExecMainCode,ExecMainStatus <unit>` prints. Read the
lines of that `ExecMainPID` by the second command of step 2, and at 0 the unit's newest by `journalctl -r -o cat -u <unit>`.
Take a refusal among them, as step 7 tells one, to the table of point 5. With none go on at `Result=success`, and at `timeout`,
the manager's kill (point 7). At any other result stop, and hand over both.

## 4. The copy

Where whoever owns the deployment asks for no copy, go to point 5. Else take points 1 to 3 of the copy page. Good end: its read
back at status 0 with no line, and its closing word, by `<earlier tod>`, at status 0. The start behind that word is point 5
here, and at a bad end the deploy waits, as it says. Write beside the copy whether it holds this page's own pause, and on a
configured root take what point 10 of the first start's page asks of it ahead of point 5.

## 5. The program and the start

1. Change the unit's program to `<new tod>`. The act is the deployment's own. Then run `systemctl daemon-reload`.
2. Run `systemctl show -p ExecStart,NeedDaemonReload <unit>`, the `sha256sum` of point 2 and the compare of `Environment`, which
   no digest covers: `systemctl show -p Environment <unit> | tr ' ' '\n' | diff "<kept>" -`. Good end: `path=<new tod>` with
   `NeedDaemonReload=no`, each digest as at point 2, and status 0 with no line from the compare. Else `<` opens what stood at
   point 2 and `>` what stands now; a `"` that moved is no difference. A share or a cap that a refusal or `tod spend` gave since
   is right, in a digest too, and so is an entry by act 3 of point 9. At any other end start nothing: one entry more can gain a
   project for good. Where else a file of `EnvironmentFiles=` changed, came or went, stop: the earlier build served with those
   of point 2. Else take act 1 once more, with `Environment` as at point 2. At a second bad end the deploy waits, as below.
3. Start the unit by step 7, and write its `from` and `MainPID` down. Good end: started healthy, with lines such as these:

       {"v":1,"status":"healthy","reason":null,"at_ms":1798621283471,"started_at_ms":1798621283315,"pid":2888180,"mode":"shadow","region":"r1"}
       tod serve: started on 127.0.0.1:18443

**Where the deploy waits,** take acts 1 to 3 with `<earlier tod>`, then point 6. At a bad end stop, but for the first row below.

At a refused start take step 1: ahead of it and behind it `failed` is right. Then *read the tries*, with `from` at that build's
first start: `journalctl -r -o short-iso --since "${from:?}" -u <unit>`. Good end: the line of that start, or the one that
refused it, as "The lines of this start" of step 7 tells one. A journal with neither ends at status 0 too: run no word, start
neither build, hand over. Where any try holds a text of the first row, take it, else the first that fits the newest refusal:

| The line holds | Go to |
|---|---|
| `are not of one life`, `behind a frame that fails`, `stands past the last position`, `as it was written` or `does not stand on the volume` | the first procedure, from its start |
| `is newer than this binary's` | act 1: the unit starts another build than `<new tod>` |
| `TOD_PROJECTS` | "The refusals" of the page of a gain, by the rule below |
| `tod serve: agent: ` or `TOD_SPEND_CAP` | "The refusal lines" of the first start's page |
| any other text | "The line of a refusal" of step 5 |

**The rule.** At `the share of <owner>/<name> in TOD_PROJECTS differs from the stored cap, <share>` set that entry to the
printed `<share>`, with a copy of point 4 or with none, run `systemctl daemon-reload`, and go on at act 2. The refused start
changed nothing, and no start gains a project by this entry. Where an entry names a project that the root lacks, and at any
other line on `TOD_PROJECTS`, a start can gain one for good: without a copy of point 4 change no entry, and take point 9. With a
copy take no second one, and go on at `paused=yes` there only at this page's own pause. Its row on an unknown outcome holds.
At `more than 8 entries`, with no copy too, take out the entries that the root lacks, run `systemctl daemon-reload`, and go on at act 2.
Behind a healthy start come back to point 6. With no refusal, or no cure at hand, take point 9, but not at the first row.

## 6. Behind the start

Set the front's names of point 2 first where this shell lacks them. With no front acts 1 to 3 fall away, since `tod status`
beside the service ends at status 3: `health.json` and the unit's lines are left, and the next stop's status word for the charge
and the bundle. Where no pause of this page stands, act 1 reads `paused=no` and act 2 falls away. Where step 6 laid a copy on a
configured root, act 1 goes by the `paused_at_ms` of its pause, and act 2 waits for the word of the deployment's owner. Behind a
service that has died `tod status` reads the root itself and can end at status 0. At acts 1 and 3 run
`systemctl show -p MainPID <unit>` behind it: at 0 or another than the healthy start's, go on as point 5 has a refused start.

1. Run `tod status "${data:?}"`. Good end: status 0 with `paused=yes` and the `paused_at_ms` of point 2, the line
   `alert kind=pause subject=store`, and `store form_level=<n> layout=<n>` with the new build's `form_level` and
   `records_layout`, which the earlier one can have too. The `spool` lines read as at point 2, and an `alert kind=pending` is
   of the pause. At another `paused_at_ms`, or at `the status read failed` (`README.md`), stop. One `spool` line more with
   `source=triage` and no `project=`, at `range=open` and `append_failure_kind=-`, is of the good end and no gained project:
   on a configured root a build prints it since issue 729's change. One such line less behind point 9 is of the good end
   too, where the deployment's record shows the earlier build ahead of that change. **At a `spool` line more than at
   point 2,** with `project=<owner>/<name>` of an entry that nobody meant, the start gained a project. That is no ground for
   point 9 by itself: the build serves, and the way back does not take the project off. Keep the entry in the value, let no
   sender post to its path, go on with act 2, and hand the name to whoever owns the deployment, who reads point 1 of the page of
   a gain. Where a copy of point 4 stands, "The copy laid back" there is that owner's choice. At any other end go to point 9.
2. Run `tod resume "${data:?}"`. Good end: status 0 with `paused=no`. At any other end run `tod status "${data:?}"`: at
   `paused=yes` with the same `paused_at_ms` say the resume once more, and at `paused=yes` again stop. Once a line reads
   `paused=no`, strike this page's `paused_at_ms` out of the record, since a later pause can carry the same figure.
3. The cut session's bundle can be claimed again once its lease is over by the store's clock (point 7), at the latest once that clock is
   more than 30 s past the stop: a session that stood between two calls at the sign can renew its lease up to there. Under a backlog the
   bundle can come last, and a task at rest waits longer. A minute on run `tod status "${data:?}"`, and again 10 minutes on, the bound of
   one run by that clock, which a call in flight can pass (`LIMITS`, `crates/tod/src/serve/run.rs`; `advance`,
   `crates/tod-kernel/src/worker/mod.rs`). Where `MainPID` is the healthy start's, each of the two has to end at status 0 with as many
   `source=` lines as `sources=` on its first line says, each of act 1 among them: else stop, as at any other end below. At
   `alert kind=pause` someone paused anew: stop. Judge each source line with `pending` above
   0 at first, but for `source=intake` beside a `source=triage`. Good end: on one a lower `pending`, or an
   `oldest_pending_age_ms` that rose by less than `at_ms` did, with no `tod cancel` said between. With no such line no session
   was seen: write so, and the deploy ends. Else go to point 9 where no alert `budget` or `restarts` stands and the lines since
   the start say `ended with no result` again and again. At any other end stop; hand over both prints and the alerts of point 2.
   These two reads are of each source as a whole: they show that the new build works it, and not that the cut bundle ran, since another
   delivery can lower the count ahead of it. That one shows by a line of its own behind the start: one of `GET /v1/reports` whose `payload`,
   in hexadecimal, holds the `id` of its posted body as the `key` of `delivery`, or `tod peer: task <id> ended with no result: ` with the task of
   the pause's line (read in the code). Until then write it down as not yet run, and hand the deploy over with that sentence: it can wait
   for its lease by the store's clock, which `store_ahead_ms` of the health document shows (point 7), behind a backlog or at a rest.
4. Where the host was booted for this deploy (not played), run `ss -ltn`. Good end: no row stands on an address other than
   `127.0.0.1` and `[::1]`, but for the service's own at the address of its start line. At one, tell whoever owns the host.

The deploy ends here. `tod check` is no step of it, since it needs a stopped root.

## 7. Behind a kill inside a call

A kill of the service or a loss of the host can fall into a session's call. Type nothing. Where nobody stopped the unit on
purpose hold no start back: let the restart policy start it, or take step 7. A later run, and no start, charges the call: whole where
its request was written and no end of it, as in the table, else nothing or what it cost (*What a kill left* of `a-scope-at-its-cap.md`).

Its sign is a `spend` line of `tod status` with `reserved_billionths` above 0 while the document reads `"leases_held":0`. What a
start does goes by the time since that call *began*, which no line tells (each row played twice, by two hands, equal ends):

| The start comes | The bundle can be claimed again | The reservation |
|---|---|---|
| up to 30 s behind the call's begin | once the lease is over, right past 30 s behind the begin at the latest | stays on the `spend` line |
| past 30 s and under 60 s | at once | stays on the `spend` line |
| from 60 s on | at once | is charged whole by that run |

A reservation that stays is charged by the first run that begins 60 s or more behind the call's begin and is of the same bundle,
or of its project once that bundle is done or cancelled. With no further bundle there it stays on its line for good: no fault.
Once charged it stands inside `settled_billionths`, and no line warns of it until a call finds no room: `alert kind=budget`,
whose `onset_ms` is the scope's creation and not that call. The room stays spent until `tod spend cap` raises it, by
`a-scope-at-its-cap.md`. The table is of a kill; the lease of a session cut by the unit's stop is over right past 30 s behind the call's
begin at the latest. These are the times from which a bundle can be claimed on a store that is not paused: under a backlog it can come
last, its reservation then goes by the time of its run, and a task with eight grants or more and no
step committed since rests first (`Worker::claim`, `crates/tod-kernel/src/worker/mod.rs`; `resting`,
`crates/tod-kernel/src/leases/mod.rs`; read in the code). Each of them is of the store's clock, and a lease is over once that clock has
passed the 30 s behind its last grant or renewal. While one service runs that clock does not go back with the host's, and a start takes it
up at the store's last write at least: behind a step backwards it stands until
the host's has passed it, and a lease can outlast a minute of real time then (`now`, `crates/tod-store-sqlite/src/lib.rs`; read in the
code). On a stopped root `store_ahead_ms` of the line `status` is how far the host's clock stands behind it. A running service keeps the
highest host time that it read, so the figure can be too low there, and 0 too (`OsClock`, `crates/tod-host-os/src/lib.rs`; read in the code).

## 8. What a reader of the reports does

- **A reader of `GET /v1/reports` goes by `next` alone,** however few lines a page holds. No rule here was played.
- **It stops at a page that it did not ask for,** and counts none of its lines. Behind a `cursor` of three numbers the page's
  `cutoff` holds the last two, and `next` is `null` or opens above the first. Not each lost query shows so (file 667).
- **`"cost_billionths":null` is no figure,** and no cost of 0. A line newer than the last scan of the costs reads so. The
  reader leaves it out of a sum, and asks for the same page again 10 s on, until `costs_at_ms` changed or its own time is up.
- **Behind a 502** it asks again: during the deploy that is the host's stop. Where it stays, read first that the query has
  its form and that the host answers, and name a smaller `limit` only then.
- **Behind a 503 with no byte,** or a close with no answer, it asks again one second on, up to a deadline of its own, and then
  reports the page as unavailable: past seven reads at work the host answers so (file 705).
- **It names a `limit` or a `cursor` only once the new host serves:** one ahead of the pages answers with 403 and no list.

## 9. The way back

**Where the three numbers of point 2 are equal, the record says that the blob store's layout stayed, and the root gained no
project since the earlier build served it, or gained one and that build knows the name `TOD_PROJECTS`,** it serves the root on
with what it holds, behind a gain by the value of act 3. A build ahead of that name, where
`grep -c TOD_PROJECTS "<earlier tod>"` prints 0, refuses a root that gained one, whatever the numbers are: point 1 of the page
of a gain has the one way back then. In a new shell hold "The two builds" of point 2 against the record first.

**Where `form_level` rose from 2 to 3,** count the store as raised from the first start of the new build on, also behind a
refused one. The way back is point 7 of the page of the raise: it lays a copy, and the posts answered since are lost. Ahead
of the stop the senders hold, and the deployment's owner records what becomes of those. Without that word lay no copy.

1. Where the new build runs and answers, take point 2 from "The front's names" on, and then point 3. Where its start was
   refused, where it ends again and again, or where no answer or no sign comes inside 60 s, take step 1 at once, at the
   price of "What a stop without the sign costs". Behind either stop read the tries, as point 5 has it, with `from` at the
   new build's first start. At a text of the first row of the table there run no word, start neither build, and take the
   first procedure from its start: no status 0 clears that line, and an earlier build can empty the log that it names.
2. Run one status word of the new build on the stopped root: `env -u TOD_FRONT_FOR "<new tod>" status "${data:?}"`. Good end:
   status 0. Where the power went inside a log's copy it also ends the earlier build's refusal by `index`, for each compartment
   that the root registers and no other (file 677; not played). An `unread` above 0 on a `spool` line is no fault: the next
   start takes those posts in. Where the earlier build prints no `spend` line, write those of this word down: a carry of the
   spend could need their figures. At any other end start no build, and read the line by "The line of a refusal" of step 5.
3. Where the earlier build is one ahead of the pages of the reports, stop each reader that names a `limit` or a `cursor`, until
   the front is back too. Then take acts 1 to 3 of point 5 with `<earlier tod>` in the place of `<new tod>`. On a root whose cap
   was raised since that build served it, the unit names the cap that the root holds now, which the refusal's own line prints.
   Where the line that refused the new build refuses this one too, or one on `TOD_PROJECTS` or `TOD_SPEND_CAP` does, the unit's
   file refuses and no build does: take step 1, set the file to the print of point 2, but for that cap, and take those acts once
   more. **At `TOD_PROJECTS lacks <entries>, which the root holds`** the root gained those projects, no word takes one off it,
   and that print alone is refused. Add to it each entry that the line prints, behind a space, with its share as printed and the
   path word that the new build's value gave it, such as `acme/gamma:1000:gamma`: by that value the earlier build serves the
   root. Where act 1 of point 6 told the gain, set it so at once. At a second refusal, or at another line, stop.
4. Take acts 1 to 3 of point 6, with the earlier build's numbers. At a bad end there stop.
5. Take the front back last, where point 1 was taken: an earlier front before the new host drops a reader's query.
6. Behind a way back at a mistyped entry no deploy was made: with the file mended, take it up at "The unit" of point 2, anew.

## Cleanup

Keep the earlier build's program and `<kept>` until whoever owns the deployment records that no way back is wanted, and the copy
of point 4 by "Cleanup after recovery" of the first procedure.

## What was measured

The plays are of earlier forms of this page. *Played* on 30 December 2026, one run a row and no bound: one host (aarch64, XFS,
systemd 252), a unit of the user's manager, a root with one project. A test program ran the service's library entry with the
feature `agent`, a stand-in for the provider, a test agent and a test client in the front's place. At `3c2d01023`, with one
build under two paths, points 2, 3, 5 and 6 and point 9 back had each act at its good end but for a second read of act 3. An
outside operator played it three times at `3ed7218bb`. A stop inside a call charged 41 at `KillMode=mixed`, in 8.1 s and 17 s,
and at `control-group` 17,396 and 17,387; behind the pause it charged 41. At `7990510f0` two outside pauses cost the bundle one
call each, and the pages alone cured a refusal by `TOD_SPEND_CAP`. At `5befd59ed` an outside operator mistyped an entry in each
of four rows on a root with two projects: a share one digit too high, missed or seen at act 2 of point 5, ended with the new
build serving, an entry misspelled in both builds' value with the earlier one, and a further entry, which gained the root a
project for good, with none. At `1f2b40f83` that row ended with the new build serving by point 6, and with the earlier one by
point 9; a session inside a call at the pause, a share whose sender pauses, and a stop by the manager inside a call each passed
once. The rows of point 7, the sentence behind them and the figures of point 3, with no session at work, are of plays apart. The 29
plays of "The room" are of a test build with a made provider and no session unit, on one host; no line here names its commit.

**Not played:** what no play met of points 2 to 6, such as a `failed` unit at point 2; a word or a read through a front; points
1, 4, 8, and a kill inside a deploy; a host restart; a real provider or agent; the system's manager; any other refused start.
