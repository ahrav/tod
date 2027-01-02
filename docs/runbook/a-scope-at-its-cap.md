# A scope at its cap

## The state

`tod status` prints the first line below, and with it the `spend` line that holds the same id behind `scope=`:

    alert kind=budget subject=<scope id> onset_ms=<n> recorded=yes
    spend source=<source> scope=<scope id> settled_billionths=<n> reserved_billionths=<n> cap_billionths=<n>

A call of that scope was denied. With `source=triage` it is the root. Its cap is `TOD_SPEND_CAP` where it holds no project.
On a root with projects `TOD_SPEND_CAP` is *the whole*, the sum of `cap_billionths` of all `spend` lines, and the root's own
cap is what the shares leave of it: the unit's setting is the whole and never the root's part. A line that ends
with `project=<owner>/<name>` is a project's, whose cap is the share in its entry `<owner>/<name>:<share>` of
`TOD_PROJECTS`. Or a start is refused by a line of step 3: set the name, take step 1, and go on at step 3.
On a root with projects this page is for a `tod` where `grep -c "with the projects' shares" "<tod>"` prints above 0. One that
prints 0 is a build from ahead of issue 790: it holds `TOD_SPEND_CAP` against the root's own line, and its cap word writes the figure there
beside the shares. Say none by it on such a root, and go to the head of point 9 of `a-deploy-of-a-new-build.md`.
Each figure is in billionths of a dollar. *The owner* is whoever owns the deployment. `README.md` says how to read
`<root>`, `<data>`, `<unit>`, *status* and *stop*. *The first procedure* is `a-start-refused-by-the-word-rows.md`.

## Set the name

    data=$(realpath -e "<root>/var/tod/data") && test -d "$data/records" && echo "$data"

Good end: status 0 with the path. Any other end: the path is wrong; correct it and run the command again.

## 1. The reads, the stop and the figures

**Ahead of the stop** read in the deployment's record what sets the unit's values, what reads those that its next start
receives, what says `tod status`, `tod pause` and `tod resume` at the operator's endpoint, and what reads the answer of
`GET /v1/health`. Where it lacks one, stop: nothing is changed yet. While the unit serves, take the `spend` lines there,
tell by *The new cap* and *The sum* below which caps have to move, and have the owner name each new cap.

**The pause and the stop.** At the manager's default `KillMode` a stop inside a call charges its scope the call's whole
reservation. So where the unit serves and the line `status` reads `paused=no`, say `tod pause`, and read the answer of
`GET /v1/health` until it holds both `"paused":true` and `"leases_held":0`. This sign has a bound of 60 s, since no call
lasts so long: with no sign by then say `tod resume`, and stop. The stop behind the sign charges no other project, and
the pause itself cuts the session at work: it runs anew behind the resume and pays its calls a second time (123 for a
bundle of 82 in a play). Then stop the unit by step 1 of the first procedure, and write down each `spend` line of:

    env -u TOD_FRONT_FOR tod status "$data"

Good end: status 0 with the `spend` lines. Any other end: stop. Where you said the pause, `paused=yes` on the first line
is that pause. Hold each named cap against these figures too:

- *The new cap* is the scope's settled and reserved figures, what the calls that you want cost, and two reservations, so
  that one cut call does not deny the scope again. Read a call's reservation as `reserved_billionths` while it is in
  flight. At most it is `TOD_REGION_UNITS` times the higher of `TOD_PRICE_IN` and `TOD_PRICE_OUT`, 32 calls a session.
  Where no figure of an earlier session of that project stands in the deployment's record, take for its calls 32 times a
  reservation, the most that one session can hold, or start from three reservations and say the word again where the
  next session is denied. A play took one reservation for the calls, and it was enough for two calls of 41. A cap of exactly
  the settled and reserved figures denies each call, since a call needs the room of one reservation above them.
- *The sum,* on a root with projects: add the new cap of each scope that has one and `cap_billionths` of each other project,
  and for the root, where it gets none, its settled and its reserved figure. A project whose settled and reserved figures
  together stand above its `cap_billionths` needs a new cap too. Where the sum is above *the owner's whole*, have the owner
  name a higher one, of the sum or more. Where the root is the scope, the cap that you type in step 2 is that whole.
- *A sum above the largest figure,* 18446744073709551615, is no cap that a word takes. Have the owner name lower shares, each at
  its project's settled and reserved figures together or more, and at 1 or more. Where the sum still stands above it, no word
  helps: leave the unit stopped and every row as it is, and hand the figures over. A root that settled 18446744073709551614
  beside two shares of 1 is such a case.
- *The owner's whole* is the figure of `TOD_SPEND_CAP` that the owner named for this root, as the deployment's record holds
  it. Read it there, and off no printed line: the sum of `cap_billionths` of all `spend` lines is what the root stores. A root
  that a build ahead of issue 790 gained stores more than that whole, by the shares. Where the record holds none, have the
  owner name it ahead of step 2.

*What a kill left* is a reserved figure with no call in flight. The cut task's next run releases a call whose request was not
written yet at nothing, and charges one whose end was written at its cost. One with its request written and no end stays or is
charged whole, by the 60 s of point 7 of `a-deploy-of-a-new-build.md`. Under a backlog the cut bundle can come last, so the
figure can stand for minutes. A TERM that reaches the service alone leaves none ("What a stop without the sign costs" there).
Where the new cap has to be low and can wait, start the unit as it was, and say `tod resume` where this step said the pause. Let
a task of that scope run 60 s or more behind the kill, take this step again, and say the word at `reserved_billionths=0`. That
can allow a lower cap at the first two ends alone: a whole charge moves the sum to settled. On the line `source=triage` of a root
with projects the wait can have no end (point 5 of `a-configured-root-gains-projects.md`). So set a longest wait with the owner,
and at its end take this step again and say the word over the figures as they stand.

## 2. The word

See first that nobody else says a word at this root until step 3 has ended. On a root with projects add `cap_billionths` of all
`spend` lines of step 1, and write the sum down as *the former whole*. Where a build from ahead of issue 790 gained this root and is
to be able to serve it again, take the copy of point 4 of `a-deploy-of-a-new-build.md` ahead of the first word: behind it that
build refuses the root, and that copy is the one way back to it. Without the copy have the owner record that there is none.

Where the root is the scope, where the sum asks for it, or where the root stores another sum than the owner's whole, say the
first line. For a project then say the second. Say each share that goes down ahead of each one that goes up, since a raise takes
its room from the root's part: from 50 and 50 under a whole of 100 to 60 and 40, the 40 goes first. A whole that goes down comes
behind the shares that go down.

    tod spend "$data" cap <the owner's whole, or the new cap of a root with no project>
    tod spend "$data" cap <the new share> <owner>/<name>

Good end of the second, and of the first on a root with no project: status 0 with the `spend` line of the scope that you meant,
the named cap behind `cap_billionths=`, the cap read last behind `was_billionths=` and `written=yes`, or `written=no` where that
cap stood. The second moves the root's part by the same sum the other way, so the whole stays. Good end of the first on a root
with projects: status 0 with `source=triage`, the owner's whole behind `whole_billionths=`, the former whole behind
`was_billionths=`, and the same last member. Its `cap_billionths=` is the root's part, so the
whole less the shares, and no fault. Write each line down.

*A word said again.* The lease lasts for one word, so another hand can have moved a cap since. Ahead of each word that this page
has you say again, read the figures by the command of step 1. Where they are those of ahead of the word, and the owner still names
that cap, say it. Where they are those that the word was to leave, it has written: go on with no word. For a share those are its
own line and the root's part moved by the same sum, and for the whole the sum of all lines. At any third state say nothing, stop,
and hand over what stood, what was meant and what stands.

| Status | Text behind `tod spend: ` | Act |
|---|---|---|
| 0 | none; the `spend` line has another scope or another cap than the one that was named, on a root with projects the first line another `whole_billionths=` | That cap stands now. Ahead of step 3 read the figures by the command of step 1. Where the scope was meant, say the word with its right cap. Take a second line that was not meant back by that project's share as you wrote it down in step 1, and see the root's part move back by the same. Take a first line that was not meant back by the former whole, and never by the root's part: at parts of 60 and 40 a mistaken `cap 80` goes back by `cap 100`. Where the former whole stands above 18446744073709551615, no word gives it back: stop. No cap goes below the settled and reserved figures of its scope together, and the whole none below the sum of the shares with those of the root, so lower a share ahead of the whole. A share goes up again by the rule of the sum. Where the right cap is refused, stop. |
| 3 | `the root is not stopped: another process holds its lease` | Read the line by "The line of a refusal" of step 5 of the first procedure, since the holder can be another process than the unit's. Then go by *A word said again*. |
| 2 | none; the line opens with `usage: tod spend ` | Type the figure in digits alone, above 0 and with no leading zero, and the name as `<owner>/<name>`. |
| 1 | `the root holds no project of that name` | No record and no text of a note was written. Hold the name that you typed against the `spend` line behind `project=`, and type it as it stands there. Where you typed that very name, the line prints a name that the stored label of this project does not bind, and no word finds it: say it no more, carry nothing of it onto the root, stop, and hand over the line with the name. |
| 1 | `the cap <figure> is below the stored spend with its reserved sum, <both> (...)` | Ask the owner for a cap as step 1 has it, above `<both>`. |
| 1 | `the cap <figure> is below the stored projects' shares with the triage root's spend and its reserved sum, <sum>` | This is the whole. Where you meant a share, the name is missing: say the second line. Otherwise lower a share that has room by the second line, where the owner names it, and say this word again. Else ask the owner for a whole of `<sum>` or more, and at a `<sum>` above the largest figure go by the bullet of step 1. |
| 1 | `this raise and the triage root's spend, <spent>, sum to more than its cap, <cap>` | `<cap>` is the root's part. At a spend that a slip carried to the largest figure no cap leaves room: raise none, and take the one road in the last part of this page. Else hold the share that you typed against the named one. Where it is right, say first each share that is to go down. Where none is, have the owner name a whole of the sum of step 1 or more, say the first line with it, and say this word again. |
| 1 | `the triage root's cap with what this share leaves passes the range of a cap` | An earlier build gained this root at a cap near the largest figure. Have the owner name the whole, say the first line with it, and say this word again. Where the first line is refused too, with a `<sum>` above 18446744073709551615, go down in parts. The root's part takes 18446744073709551615 less its `cap_billionths=`: lower shares by that much together, none below its project's settled and reserved figures or below 1. Then say the first line with a whole that the owner names for now, of its `<sum>` or more, which lowers the root's part, and lower the shares further: with a part of 18446744073709551614, a spend of 18446744073709551612 and one unused share of 4, the share goes to 3, the whole to 18446744073709551615 and the share to 1. Only where no share can go lower and the first line is still refused so does no word of this build mend the root: say neither again, leave the unit stopped and the rows as they are, and hand both lines over. |
| 1 | `the store refused the commit, and nothing was written` | No cap moved at this word. Go by *A word said again*: two words with the same two figures for two scopes inside one millisecond of the store's clock meet this line. At this line again, stop, and hand over `store_ahead_ms` of the line `status` too: above 0 it is how far the host's clock stands behind the store. |
| 1 | `the commit's outcome is unknown; tod status shows what stands`, or `standard output failed` | The cap can stand: go by *A word said again*. |
| any | none: the word was killed inside its run | It has written all of its change or none: go by *A word said again*. Said again with nobody else at the root, it ended at `written=yes` or `written=no`, and the cap stood in both (23 words killed so, outside readings on one host). |
| any | any other end | Read the figures by the command of step 1, and stop. Hand them over with the line of each word that wrote, and say whether the pause of step 1 stands. Where a cap moved, the unit starts no more with its former values: the way on is step 3 with the caps that stand, and the way back is the act of the first row. |

## 3. The settings and the start

Where a share that stands, or the cap of a root with no project, is another than the owner named, take step 2 first. On a root
with projects add `cap_billionths` of all `spend` lines and hold the sum against the owner's whole of today: at another sum set
nothing, say the first line of step 2 with that whole, by *A word said again*, and take this step again. Then set
`TOD_SPEND_CAP` to the owner's whole, which is the root's `cap_billionths` where it holds no project, and the share in the
project's entry of `TOD_PROJECTS` to that of its line, digit for digit and nothing
else, by what step 1 read in the record, and write both down there. Then read what the next start receives:

    systemctl daemon-reload && systemctl show -p Environment,EnvironmentFiles,NeedDaemonReload <unit>

Good end: `NeedDaemonReload=no`, and both figures behind `Environment=` or in a file that `EnvironmentFiles=` names. At
any other end correct the values, and run it again. Then start the unit by step 7 of the first procedure. With a former
value the process ends at status 1 while `systemctl start` can end at status 0, and the unit reads `ActiveState=failed`.
Then the journal holds, behind `tod serve: stores: `, `in TOD_PROJECTS differs from the stored cap, <share>` or
`TOD_SPEND_CAP is unset or differs from the stored triage cap, <cap>`, on a root with projects the same words to `triage cap`
and then ` with the projects' shares, <sum>; it is <setting>, and the least that fits is <least>`, or, behind
`tod serve: agent: `, `the shares sum to more than TOD_SPEND_CAP`: take this step again. But where the value names a project that
the root lacks, no act here moves its share: leave the unit stopped, and take the row of that line in
`a-configured-root-gains-projects.md`.

*Behind the line with `<sum>`.* `<sum>` is what the root stores, and no act copies it into the unit. Where the setting is not
the owner's whole, set it so. Where `<sum>` is another figure than that whole, say the first line of step 2 with the owner's
whole, and take this step again. `<least>` is the least figure that this word takes: below it lower a share, or have the
owner name a higher whole. `<least>` is no promise of a start. Hold the settled and the reserved figure of each project
together against its `cap_billionths` too: one above it keeps the root from a start under any whole. It needs the second line
of step 2 with that figure or more, and the whole has to be `<least>` with each such excess added, or more. Nor does `<least>`
count a project that the value names and the root lacks: its share comes on top. Where the whole that is needed stands above the
largest figure, or `<least>` reads `out of range`, go by the bullet of step 1. At `out of range` for `<sum>` alone `<least>` holds.

*At `a root with projects serves no scope above its cap: <scope> holds a spend with its reserved sum of <use> over a cap of
<part>`* what that scope settled, as by a carry, stands with what it reserved above its cap. Take step 1. For a project have the
owner name a cap of `<use>` or more. For the triage root have a share lowered or the whole raised, by what `<use>` has above
`<part>` or more. The start names one scope, so read each of the others too.

At a healthy start say `tod resume` where step 1 said the pause, good at `paused=no`: a start does not end a pause.
Good end: the scope's next report is written, or its `settled_billionths` stands above its settled and reserved figures
of step 1 together. The word ended the former alert; at a new one take step 1. A denied task is claimed again by itself.
One claimed 8 times or more behind its last step rests first, at most 160 minutes behind its last lease's end, and
`tod status` lists it as `alert kind=restarts subject=<task id>`: wait for it. Where `tod status` reads `paused=yes`,
the wait is the pause and not that rest.

## What the word does not do, and what was measured

It moves no cap of a running service, lowers no spend and takes no project out. A copy of `<data>` taken ahead of it
holds the former cap.

Each call is held against the cap of its own scope alone, and on a root with projects the caps sum to the whole
(`docs/decisions/790-the-shares-of-the-projects-come-out-of-the-cap-of-the-triage.md`). A carry moves the settled figure and
leaves the reserved one. Where the two of the root's row together reach its cap, no call of the root's own finds room, and each
project's goes on. Where the two of any row stand above its cap, a root with projects does not start, at a carried figure below
that cap too. A root with no project starts all the same, and its cap then denies each call. Where a project's carry
was typed too high and nothing ran behind it, take "A figure was typed too high" in step 6 of the first procedure. Else raise
that share: its alert stands until then. Where the figure stands past several shares, the whole goes first, by the sum of
step 1. At the largest figure, 18446744073709551615, no cap leaves room: the copy of the paused root is the one road.

Each play was on one host, with sessions in units, a made provider and a made client in the
front's place. At `59bb48cef745`, twice by this page alone: a project denied behind two cut calls came back, once
behind a new root's cap, and the other's records stood. Twice with a call of the other project in flight: the stop with
no pause charged it a whole reservation; behind the pause and its sign it charged none, and no session ran until
`tod resume`. At `9670529bf389`, once by this page alone, with such a call in flight: the denied task was done, no alert
stood, and the cut call cost 41. Later, at `6841b20aeba6`, once each with no unit: a TERM to the service inside a call charged 41, and a kill left
17,384 reserved, which stood 46 s behind it beside its done task and was charged whole by another task's run 75 s behind it;
and each sentence above on a row at its cap. The two other ends of a cut call are read in the code. An outside operator played the
kill and these sentences too, at `32798ce13`, once each, in units. Not
played: the words since then, the way back from a wrong cap, the refused commit, *A word said again*, the order of several shares,
a sum above the largest figure, and each act on the owner's whole, which is
read in the code of issue 790 and its cases.
