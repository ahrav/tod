# A configured root gains projects

## The state

The root `<root>` is served configured (`tod status` prints a line `source=triage`) and is to hold its first project or
one more. Or a start of it ended at status 1 with a line on `TOD_PROJECTS`: set the names, and go to "The refusals".

A *project* is one repository, named `<owner>/<name>`. `TOD_PROJECTS` in the unit's environment names each one with its
share of `<cap>`, the root's `TOD_SPEND_CAP`. `<cap>` is *the whole*: each share comes out of the cap that the root stores for
its own calls, *the root's part*, and the unit's setting stays the whole and is never the root's part. A start *gains* each
named project that the root lacks (*file 605*,
`docs/decisions/605-a-project-is-a-scope-and-a-source-cursor-below-the-triage-ro.md`). `README.md` says how to read
`<root>`, `<data>`, `<unit>`, *status* and *stop*. *The first procedure* is `a-start-refused-by-the-word-rows.md`, and
*step N* a step of it. *The copy page* is `a-copy-of-the-data-directory.md`, *the first start's page*
`a-first-configured-start-on-a-fresh-root.md`, *the way back's page* `the-way-back-from-a-configured-root.md`. *No line*
marks what no landed line and no code gives a command for. On a planned gain read in the deployment's record ahead of
point 3, with the unit up, and stop where it does not say: what sets `TOD_PROJECTS`; what stops, binds and starts each
sender; what points 1 and 3 of the copy page ask of it; what puts a copy out of a session's reach and hands it back.

## Set the names

    data=$(realpath -e "<root>/var/tod/data") && at=$(date -u +%Y%m%dT%H%M%SZ) && test -d "$data/records" && echo "$data $at"

Good end: status 0 with one line, the path and the time. Write both down. "Set the names" of the first procedure says
what to do at any other end, in a new shell and where the host restarted.

## 1. What no word undoes

A project's name stands for the life of the root: no word and no page takes a project off it or renames it. A mistyped
name that passes the form is a project for good, and keeps one of the root's 8 places. A project's share moves by the
word `tod spend <data> cap <share> <owner>/<name>` alone, so a share of 3 where 3,000,000,000 was meant is raised by it:
`a-scope-at-its-cap.md` says how. A share can be lowered to the project's spend with its reserved sum, and to no less
than 1: what it gives up of `<cap>` goes to the root's part and is free for a later entry.
The one road from two projects to one is the copy of point 4 laid back. It costs the triage root and every
other project all work since, and each later gain. The root of two then stands moved beside `data`. An earlier build is
no way back: one of form level 3 with no projects refuses such a root at its start, `status` and `replace-spool` with
`the store holds another count of source cursors than one`, and opens it at `pause`, `resume` and `cancel`. One of form
level 2 refuses all six with the line `the record store's form level 3 is newer than this binary's form level 2`.

## 2. The entries

`TOD_PROJECTS` holds 1 to 8 entries split at single spaces, each `<owner>/<name>:<share>` or
`<owner>/<name>:<share>:<word>` (`judged`, `crates/tod/src/serve/projects.rs`):

- `<owner>` and `<name>` are 1 to 100 bytes each of ASCII letters, digits, `-`, `_` and `.`.
- `<share>` is in billionths of a dollar: a whole number from 1, no sign or leading zero. The shares of the projects that the
  root lacks sum to at most the root's part less what the triage root (the scope of the source `triage`) spent and reserved.
  `tod status` prints the three on its line `spend source=triage`, as `cap_billionths=`, `settled_billionths=` and
  `reserved_billionths=`. Leave room at the first gain, also for the tasks under `triage` that are not done: a root whose shares
  take all of `<cap>` is closed to a further project and to each call of its own, until `tod spend cap` lowers a stored
  share or raises the whole (`a-scope-at-its-cap.md`). A spend that was carried onto the root counts here too.
- `<word>` is 1 to 64 bytes of lowercase letters, digits and `-`, and `/v1/intake/<word>` is that project's path. With
  two entries or more at most one has no word, and its path is `/v1/intake`.

**The earlier value** is the unit's own ahead of this gain. Read it by "What a start will receive" of the first start's
page, and write it into the deployment's record with its words, or that the name is not set, and each sender's path: no
word is stored or printed. At a refused start it is the last value that served, and stop where no record holds it.
**The new value** names every project that the root holds already, each with its stored name, share and word. Leave out
an entry whose stored share the record lacks: point 5 is then refused with no record of the stores changed, and the line
`TOD_PROJECTS lacks <entries>, which the root holds` prints it as `<owner>/<name>:<share>`. Type each new entry once,
and compare it with the repository's own name, letter for letter and case for case. Write this value down too. What sets
it: no line. Set it behind point 4 alone, since any start with it gains the project.

## 3. The senders stopped, and the drain

Each `tod carry` whose path or whose path's project changes stands still from ahead of the start with the new value until
its own act of point 7 is done. A pass in between can end at status 0 with `left=0` while its new files become events of
another project, and another sender then meets a 403 (the play in `the-carry-word.md`).

What stops each sender and keeps it off until point 7: no line. Set a longest wait, and read the drain by act 3 of point
2 of the way back's page. Read `paused` in the same print: a paused service claims no task, so at a pause
stop, and leave its end to whoever set it. Go on with point 4 once the drain reads 0, or at the end of the wait,
whatever it reads. A root with an undone bundle under a spent share never reads 0. A stop inside a provider call has its
price by the unit's `KillMode` ("What a stop without the sign costs" of `a-deploy-of-a-new-build.md`),
on the share of that call's project, or on the triage root for a bundle under `triage`, and
the start works the bundle again in a second session: in one outside play 17,551 billionths on that project's share,
where the other project's bundle cost 82. What is left under `triage` at a first gain spends on under the root's part, and an
answer costs at most what its call reserved, so the
root and its projects together stay inside `<cap>`
(`docs/decisions/790-the-shares-of-the-projects-come-out-of-the-cap-of-the-triage.md`).
Where that part is too small for a call of such a task, the call is denied until `tod spend cap` gives the part more: a lower
share does, and so does a higher whole.

## 4. The unit stopped, and the copy

Take points 1 to 3 of the copy page as they stand, the stop of step 1 in them, to status 0 of its closing word with
`paused=no`: the start named there is that of point 5 here. At `paused=yes` stop as in point 3: step 7 serves the root
on. Take this copy ahead of **each** start that gains a project, and write the earlier value beside it in the record.
Gain from a clean stop with no call in flight where the wait gives one. The price of a call that a kill met ahead of the
gain stays on the triage root's row and counts against each later gain either way: as a reservation where the backlog
ran inside the minute behind that call's begin, and as settled spend where it ran later. No word gives it back (outside
plays).

## 5. The one start with the name set

**Where the closing word of point 4 prints `reserved_billionths` above 0 on the line `spend source=triage`,** a kill left a
call's reservation there, which takes its room from each later gain (point 4). Behind the gain no new post makes a task under
`triage`, so once the last of those has ended the sum stays for good. Where no project stands yet you can settle it first. Take
act 1 below ahead of that start too, for the copy of point 4 and each other one. A minute behind the kill, with the senders still off,
start the unit once more with the earlier value: started at once, it runs the cut bundle at about 31 s, and the sum stays reserved
(played outside). Let one bundle under `triage` run 60 s or more behind the kill: the cut one, or one that the
owner has a single sender post. With neither, leave this run out. Then take points 3 and 4 again with a new `at`: that copy is
the copy of point 4 from then on, by its path in the record, and the earlier one stays out of a session's reach until the
cleanup. Good end: `reserved_billionths=0`. Room comes back only where the call wrote no request or had its end written
(`a-scope-at-its-cap.md`, *What a kill left*). Else write the sum into the deployment's record, and go on.

In this order, at each start of this page with a changed value:

1. Take what point 10 of the first start's page asks of each copy, since sessions run behind this start.
2. Set the value, and compare it by "What a start will receive". Where that changed the unit's own file, "The host's
   readings" of the first start's page are owed again.
3. Compare each project of the earlier value by its name: the same share, and the same word or none. No start refuses a
   moved word, and that path's bundles then run on another project's share. Stop at a difference that is not meant.
4. Take step 7. Good end: started healthy, as step 7 has it.

**The refusals.** Each ends the start at status 1. Take step 1 ahead of the act, since a restart policy can start the
unit again. The first six open with `tod serve: agent: TOD_PROJECTS: ` and come ahead of any path, so `health.json` is
of an earlier start. The others open with `tod serve: stores: <data>/records: ` and come behind the bind of the
listener, so `health.json` is of this start: `unhealthy` with the reason `stores`. Two of them, in one row of the table, read
what the root stores and come ahead of that bind and of each comparison with the value. Where this gain has no copy, take
point 4 ahead of the act, with the senders stopped. At each refusal first compare the name, share and word of each
stored project with the earlier value, since a misspelled one reads as new. Change a new entry only where all are right.

| The rest of the line | The act |
|---|---|
| `outside its form` | The line names no entry. Compare each one with point 2, with no space at either end of the value. |
| `more than 8 entries` | Take out entries that the root lacks. |
| `one name twice` | Take out one of the two. A stored project keeps its stored share. |
| `the shares sum to more than TOD_SPEND_CAP` | Add `cap_billionths=` of all `spend` lines of `tod status`, and hold the sum against *the owner's whole*, the figure of `TOD_SPEND_CAP` that the deployment's record holds for this root. Copy no printed sum into the unit. At another sum take steps 1 and 2 of `a-scope-at-its-cap.md` first, and come back here with the unit still stopped: the cap word with the owner's whole comes ahead of this gain, and a start by its step 3 would meet this line again. `TOD_SPEND_CAP` is that whole, and each stored project's entry takes its own stored share. Then, ahead of any start, lower the shares of the projects that the root lacks, until they sum to at most the root's part less its settled and its reserved figure. Where the stored shares leave no room for it, stop this gain, or have the owner lower a stored share or raise the whole by `tod spend cap` (point 2). |
| `two entries with no path word` | Give a word to each project that the root lacks. |
| `one path word twice` | Give another word to a project that the root lacks. |
| `the share of <owner>/<name> in TOD_PROJECTS differs from the stored cap, <share>` | Set that entry to the printed `<share>`. |
| `TOD_PROJECTS lacks <entries>, which the root holds` | For each printed entry: where the value names that project in other letters or another case, set the name there to the printed one. Else add the printed entry, with its word from the record. Where you cannot tell which, stop. |
| `the shares of TOD_PROJECTS and the triage root's spend, <spent>, sum to more than its cap, <part>` | `<part>` is the root's part, and the shares are those of the projects that the root lacks. Where `<spent>` is `out of range` or reaches `<part>`, no share fits: stop this gain, or lower a stored share or raise the whole by `tod spend cap` (point 2). Else lower the shares of projects that the root lacks, until they sum to at most `<part>` less `<spent>`. |
| `TOD_SPEND_CAP is unset or differs from the stored triage cap with the projects' shares, ` and more, or `a root with projects serves no scope above its cap: ` and more | The first is about the whole, and the second about a scope whose settled and reserved figures together stand above its cap, as a carry can leave them: step 3 of `a-scope-at-its-cap.md` reads both. Both are about what the root stores, so the earlier value ends at the same line. |
| `the commit of the projects of TOD_PROJECTS has an unknown outcome, and the root may hold them` | With the unit stopped, run the word of point 6 first, since the root may have gained. One commit gains every entry of the value or none, also where the start is killed inside it (`gain_roster_locked`, `crates/tod/src/serve/projects.rs`; 30 of 30 kills in an outside play). Where the lines of a new project stand, all are held for good: take no copy. Where none stands and this gain has no copy, take point 4 first. Then start with the same value (played behind 48 of 48 kills). |

Behind the act write the corrected value down, and take this point again. Stop at the same line and name again, at
`the store refused the commit of the projects of TOD_PROJECTS`, and at every other line that names `TOD_PROJECTS` or a
project. A differing share is told ahead of a missing project, and in outside plays the start changed no record of the
stores: over four of these lines, and in 40 of 40 refused starts of a changed name, each followed by a start with the
recorded value at status 0. Behind each line but the last, and but the row of the two that read what the root stores, the root
serves on by this point with the earlier value.

## 6. What is read behind it

Where point 3 read 0, stop the unit by step 1, run the word below, and start it by step 7. Else a session can be at
work, and that stop can charge one more reservation: say `tod status "${data:?}"` beside the running service, by act 3
of point 2 of the way back's page. Where the deployment's record names no front, wait the longest wait again, take the stop at that price, run
the word below, and start the unit by step 7.

    env -u TOD_FRONT_FOR tod status "${data:?}"

Good end: status 0 with three lines for each project of the value. One opens with `source=<label>`, where the label is
`p-` and 24 hexadecimal digits. One opens with `spool source=<label>` and one with `spend source=<label>`, and both end
with `project=<owner>/<name>`. More than 60 s behind the last check, `state=stale` and an alert of the kind `stale` are
no fault on a stopped root. Compare each name once more, and each share with `cap_billionths=` on the `spend` line. At a
wrong name take "The copy laid back" ahead of point 7, while no sender has posted, and at a wrong share
`a-scope-at-its-cap.md`. At any other end read the line by "The line of a refusal" of step 5.

## 7. The senders' turn

A sender posts to its project's path, and one that uses `tod carry` gives it that path's word, or none at `/v1/intake`
(`the-carry-word.md`). Where every project has a word, `POST /v1/intake` answers 403. Where a sender's path changed, a
`tod carry` stands still by point 3 until it has changed its word and moved its record away by step 3 of that page. The
next pass sends every file that still stands in the directory. A path that was given to another project counts as a
changed one, though its text is the same. The first gain is no such case for a file with a `202` line: the root holds
that event, and the record retires it rightly. What binds and starts a sender: no line. A delivery from ahead of the
first gain, sent again, can be a second event (SL7 of ticket 606's entry, with the one held body that is dropped as a
repeat), and so can one that another project's path took, sent to this one. Each such file leaves the directory ahead of
that move.

While the service starts, a post is answered 503 or, by the front, 502. (Not met in four starts and 1,680 posts: by reading, that
span is one commit and one write of the health file.) `accepted` of a project's entry in the document
counts answered posts and no events, and a held body counts under `intake` and under no project. The member `home` of a
report's line names the project under which the delivery was worked.

## The copy laid back, and the cleanup

1. The senders stopped: set the names again, and take step 1. Change the user of the copy of point 4 back, and no more.
2. Set the earlier value, or take the name out where there was none, by acts 2 and 3 of point 5, since a start with the
   new one gains the projects again. At a line with `TOD_PROJECTS lacks` ahead of act 3 here, add no entry.
3. Take step 6 with that copy: it pauses a configured root. Where it lays nothing, as at `class=operation` (point 4 of the copy page),
   the new value alone serves the root. In its carry of the spend the root's figure takes in each project that this copy drops: add the
   `settled_billionths` and the `reserved_billionths` of its `spend` line, on the root that step 6 moved aside, to the root's own, and
   say the sum once with no name: `tod spend "${data:?}" carry <the sum>`. It is the root's own spend from then on, so a later gain has
   that much less room. Behind such a gain carry nothing by that project's name: it would count twice.
4. Take what point 10 of the first start's page asks of that copy and of the directory that step 6 moved. Take step 7.
5. Take step 1, run the word of point 6, and leave the unit stopped until act 6. Good end: status 0 with the projects of
   the earlier value and no other, so with no line of a project where it named none. Else keep the pause, and stop.
6. `tod resume` lifts the pause, on the word of whoever owns the deployment. Then take step 7. Each sender goes back to
   its path beside the earlier value, a `tod carry` as in point 7; one with none stays stopped: `/v1/intake` can be
   another project's, and no line tells of it. That owner decides on each delivery answered since the copy: a resend can
   be a new event, charged anew. So a `tod carry` makes no pass until each file that it would send, that can have been
   answered since the copy and that the owner has not chosen to send again is out of its directory (step 3 of that
   page); where those files cannot be told, it stays stopped. One whose path changes would send every file. One whose
   path stays keeps its record and would send each file with no `202` line, also where the reply was lost or the line was
   not written. That record retires each other file answered since the copy, though this root does not hold it: for one
   that the owner chose to send again, take its lines out by that page's "A copy in the record's place".

"Cleanup after recovery" of the first procedure keeps and removes each copy of point 4, behind a good gain too, on that
owner's recorded word and as the user that the record names for it. The directory that step 6 moved can hold the only
record of the work since the copy: hand its path over, and remove it on a recorded word for that directory alone.

## What a deployment decides

- **The size of a share.** One death of the service inside a provider call charges that call's whole reservation on the
  project's share, once, so it can spend a share under two reservations. Take a share of 50 reservations of a call or
  more: at 50, five deaths in three orders cost five of the fifty, and no reservation was charged twice (outside plays).
  A reservation is `TOD_PRICE_IN` for each byte of the request's body and 1,024 more, and `TOD_PRICE_OUT` for each of
  2,000 tokens: the most that one call is charged (`quote`, `crates/tod-model-cli/src/lib.rs`; read in the code). A share
  with room for one reservation beside its expected spend denies each later call once a cut call has cost that one (point 7
  of `a-deploy-of-a-new-build.md`), until `tod spend cap` raises it. *What a kill left* of `a-scope-at-its-cap.md` says what a kill leaves there, until when.
- **The room for a log.** Every project writes into the one compartment of the triage root. So the room that decision file 682
  names for a compartment, 448 MiB and one transaction more, is taken once for the root and not once for each project.
- **A spent share.** A call denied at a share prints `alert kind=budget subject=<the project's scope id>` in
  `tod status`: go to `a-scope-at-its-cap.md`. The project's source line stands at `state=busy` with `pending` above 0,
  and behind the eighth grant of a task a second alert, `alert kind=restarts subject=<task id>`, names the task. The
  other projects' bundles are worked meanwhile (an outside play). A figure that `tod spend ... carry` wrote for a project
  stands for good, but for a copy of the stopped root taken ahead of it.
- **A path word that moves.** Change a word only where the drain reads 0, by point 5, and move each sender to its
  project's new path in the same change, a `tod carry` by its new word and with its record moved away (points 3 and 7).
  Behind a swap with a session dead and its bundle undone, the second post was worked and charged under the other
  project, and no start, word or answer told of it (an outside play).
- **One failure that several projects post.** One project pays the session, and each other reads a repeat that cites the
  paying project and its own. Deliveries that arrive inside one provider call are taken in together in the order of the
  source labels, and the first of them pays. So under long calls a project can pay for a failure that another posted most
  of a minute sooner (35.0 s, under calls of 40 s, twice). A pause, a cancel, a quiet end or a kill inside one project's session costs
  that project the cut call, at a kill the call's reservation. Another project that posted the same failure then works it in a session
  of its own and pays too: 41 and 82 in the place of 82. So a share bounds what the first sightings of a project cost, and a project at
  its share still gets the judgment of a failure that another has paid for.
- **A long backlog.** Post it in parts, and wait one provider call's length or more between two parts: a part is served apart from the
  one ahead only where a call ended between them. The projects are served in runs of up to 64 bundles, in the order of their source
  labels, and the bundles of one take-in of one project in no promised order (twelve bundles, two orders, played outside). A project
  that posts behind a busy one stands behind that one's whole backlog of the moment, and every project is served.
  The busy one's line `source=<label>` shows it by its `pending`, and from 60 s on the waiting one has its own `alert kind=pending`.
  On one host, on eight projects with a backlog and calls of 2 s, the second project's first report came 278 s in
  and the eighth's 1,914 s in. With the same backlog posted in four parts one first report came 144 s in, and that reading
  names no project.
- **A cancelled task** (`tod cancel`) keeps what it spent on its project's share, a whole reservation where a kill met its call
  first. That sum reaches the `spend` line with the project's next run, a minute or more behind the call, and no report names it: the
  project's reports add up to less than that line. The task's bundle stands in no report, and the
  project's `accepted` counts it all the same: name the bundle to the project by the deployment's own means.
- **A pause** is of the store and of no project: under it each project's bundle is answered 202, is taken in and stands
  pending under its own project, and no word pauses one project (an outside play).

## What was measured

An *outside play* is one run on one host by a reader that built none of the service, with a made provider and a test
agent. This page alone was played once, on 30 December 2026 at `5cce90d38e8f`, on a release build of `85e779b3e27b`: 26
compared ends, two places set right since (point 1, the laid copy), three acts with no line here: the value set in the
unit's file, the read of what a start will receive, the word through a running service. The others are of 29 December:
at `92e8ff88e7e2`, but the share under two reservations at `0202098278b6`, the four refusal lines at `2fd956c5420e`, and
the 40 starts, the kills, the stopped call and the pause at `ea7c52eec9b6`, `b5929201c023` or `76af531c655c`. No figure
is a bound. On 30 December 2026 at `6841b20aeba6`, once each with no unit: a gain over a sum that a kill had left, the later gain that it refused, and act 3 of
"The copy laid back". An outside operator played these at `32798ce13` too, once each, in units. Six outside runs of a test build, on a
root of eight with no session unit, played the first three sentences of "One failure that several projects post": there
`accepted` counts answered posts and no events. On 31 December, on one host, an outside reader read the 48 kills on the release build
with no session, and `accepted`, `home`, one shared failure with a cancel, a pause, a quiet end and a kill inside its session, and a
cancelled task on a test build with the test switch, a made provider and no session unit. The four starts under 1,680 posts are an
outside reading too. No line here names the commits. **Not played:** the table's acts but the value set again; a real provider, agent or sender.
