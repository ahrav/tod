# A configured root gains projects

## The state

The root `<root>` is served configured (`tod status` prints a line `source=triage`) and is to hold its first project or
one more. Or a start of it ended at status 1 with a line on `TOD_PROJECTS`: set the names, and go to "The refusals".

A *project* is one repository, named `<owner>/<name>`. `TOD_PROJECTS` in the unit's environment names each one with its
share of `<cap>`, the root's `TOD_SPEND_CAP`. A start *gains* each named project that the root lacks (*file 605*,
`docs/decisions/605-a-project-is-a-scope-and-a-source-cursor-below-the-triage-ro.md`).

`README.md` says how to read `<root>`, `<data>`, `<unit>`, *status* and *stop*. *The first procedure* is
`a-start-refused-by-the-word-rows.md`, and *step N* a step of it. *The copy page* is `a-copy-of-the-data-directory.md`,
*the first start's page* `a-first-configured-start-on-a-fresh-root.md`, and *the way back's page*
`the-way-back-from-a-configured-root.md`. *No line* marks what no landed line and no code gives a command for. On a
planned gain read in the deployment's record ahead of point 3, with the unit still up, and stop where it does not say:
what sets `TOD_PROJECTS`; what stops, binds and starts each sender; what points 1 and 3 of the copy page ask of it; and
what puts a copy out of a session's reach and hands it back.

## Set the names

    data=$(realpath -e "<root>/var/tod/data") && at=$(date -u +%Y%m%dT%H%M%SZ) && test -d "$data/records" && echo "$data $at"

Good end: status 0 with one line, the path and the time. Write both down. "Set the names" of the first procedure says
what to do at any other end, in a new shell and where the host restarted.

## 1. What no word undoes

A project's name and its share stand for the life of the root: no word of `tod` takes a project out, renames it or
changes its share. A mistyped name that passes the form is a project for good, and so is a share of 3 where
3,000,000,000 was meant. Such a project keeps one of the root's 8 places and its share of `<cap>`, which no later entry
can use, since the value names every stored project and all shares are summed. The one way back is the copy of point 4,
and it takes back the whole root: the laid root lacks what the triage root and every other project accepted, reported
and spent since, and each later gain. The replaced directory stands beside it. An earlier build is no way back.

## 2. The entries

`TOD_PROJECTS` holds 1 to 8 entries split at single spaces, each `<owner>/<name>:<share>` or
`<owner>/<name>:<share>:<word>` (`judged`, `crates/tod/src/serve/projects.rs`):

- `<owner>` and `<name>` are 1 to 100 bytes each of ASCII letters, digits, `-`, `_` and `.`.
- `<share>` is in billionths of a dollar: a whole number from 1, no sign or leading zero. All shares sum to at most
  `<cap>` less what the triage root (the scope of the source `triage`) spent and reserved. What prints it now: no line.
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

What stops each sender and keeps it off until point 7: no line. Set a longest wait, and read the drain by act 3 of point
2 of the way back's page. Read `paused` in the same document or print: a paused service claims no task, so at a pause
stop, and leave its end to whoever set it. Go on with point 4 once the drain reads 0, or at the end of the wait,
whatever it reads. A root with an undone bundle under a spent share never reads 0. A stop inside a provider call charges
one whole reservation on that call's share, or on the triage root for a bundle under `triage`, and the start works the
bundle (not played). What is left under `triage` at a first gain spends on under the root's own cap, so the root and its
projects can together pass `<cap>`, by the sum of the shares at most (SL6 of file 605).

## 4. The unit stopped, and the copy

Take points 1 to 3 of the copy page as they stand, the stop of step 1 in them, to status 0 of its closing word with
`paused=no`: the start named there is that of point 5 here. At `paused=yes` stop as in point 3: step 7 serves the root
on. Take this copy ahead of **each** start that gains a project, and write the earlier value beside it in the record.

## 5. The one start with the name set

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
listener, so `health.json` is of this start: `unhealthy` with the reason `stores`. Where this gain has no copy, take
point 4 ahead of the act, with the senders stopped. At each refusal first compare the name, share and word of each
stored project with the earlier value, since a misspelled one reads as new. Change a new entry only where all are right.

| The rest of the line | The act |
|---|---|
| `outside its form` | The line names no entry. Compare each one with point 2, with no space at either end of the value. |
| `more than 8 entries` | Take out entries that the root lacks. |
| `one name twice` | Take out one of the two. A stored project keeps its stored share. |
| `the shares sum to more than TOD_SPEND_CAP` | Lower the share of a project that the root lacks. Where the stored shares leave no room for it, stop this gain. |
| `two entries with no path word` | Give a word to each project that the root lacks. |
| `one path word twice` | Give another word to a project that the root lacks. |
| `the share of <owner>/<name> in TOD_PROJECTS differs from the stored cap, <share>` | Set that entry to the printed `<share>`. This line comes ahead of the next one. |
| `TOD_PROJECTS lacks <entries>, which the root holds` | For each printed entry: where the value names that project in other letters or another case, set the name there to the printed one. Else add the printed entry, with its word from the record. Where you cannot tell which, stop. |
| `the shares of TOD_PROJECTS and the triage root's spend, <spent>, sum to more than its cap, <cap>` | Where `<spent>` is `out of range`, or `<spent>` and the stored shares reach `<cap>`, no share fits: stop this gain. Else lower the shares of projects that the root lacks, until all sum to at most `<cap>` less `<spent>`. |
| `the commit of the projects of TOD_PROJECTS has an unknown outcome, and the root may hold them` | Take no copy, since the root may have gained. With the unit stopped, run the word of point 6. A project whose two lines stand is held for good, and the same value started again gains the rest (not played). |

Behind the act write the corrected value down, and take this point again. Stop at the same line and name again, and at
every other line that names `TOD_PROJECTS` or a project, such as
`the store refused the commit of the projects of TOD_PROJECTS`. In an outside play over four of these lines the start
changed no record of the stores. Behind each line but the last the root serves on by this point with the earlier value.

## 6. What is read behind it

Where point 3 read 0, stop the unit by step 1, run the word below, and start it by step 7. Else a session can be at
work, and that stop can charge one more reservation: say `tod status "${data:?}"` beside the running service, by act 3
of point 2 of the way back's page. With no front named, wait the longest wait again, and take the stop at that price.

    env -u TOD_FRONT_FOR tod status "${data:?}"

Good end: status 0 with two lines for each project of the value. One opens with `source=<label>`, where the label is
`p-` and 24 hexadecimal digits. The other opens with `spool source=<label>` and ends with `project=<owner>/<name>`. More
than 60 s behind the last check, `state=stale` and an alert of the kind `stale` are no fault on a stopped root. Compare
each name once more: at a wrong one take "The copy laid back" ahead of point 7, while no sender has posted. At any other
end read the line by "The line of a refusal" of step 5. A project's share and its spend: no line.

## 7. The senders' turn

A sender posts to its project's path. Where every project has a word, `POST /v1/intake` answers 403. What binds and
starts a sender: no line. A delivery from ahead of the first gain, sent again, is a second event (ticket 606's entry).

## The copy laid back, and the cleanup

1. The senders stopped: set the names again, and take step 1. Change the user of the copy of point 4 back, and no more.
2. Set the earlier value, or take the name out where there was none, by acts 2 and 3 of point 5, since a start with the
   new one gains the projects again. At a line with `TOD_PROJECTS lacks` ahead of act 3 here, add no entry.
3. Take step 6 with that copy: it pauses a configured root. Where it lays nothing, the new value alone serves the root.
4. Take what point 10 of the first start's page asks of that copy and of the directory that step 6 moved. Take step 7.
5. Run the word of point 6. Good end: the projects of the earlier value and no other. Else keep the pause, and stop.
6. `tod resume` lifts the pause, on the word of whoever owns the deployment. Each sender goes back to its path beside
   the earlier value, and one with none stays stopped: `/v1/intake` can be another project's, and no line tells of it.
   That owner decides on each delivery answered since the copy: sent again it is a new event with its own charge.

"Cleanup after recovery" of the first procedure keeps and removes each copy of point 4, behind a good gain too, on that
owner's recorded word and as the user that the record names for it. The directory that step 6 moved can hold the only
record of the work since the copy: hand its path over, and remove it on a recorded word for that directory alone.

## What a deployment decides

- **The size of a share.** One death of the service inside a provider call charges that call's whole reservation on the
  project's share, once, so it can spend a share under two reservations. Take a share of 50 reservations of a call or
  more: at 50, five deaths in three orders cost five of the fifty, and no reservation was charged twice (outside plays).
  A reservation is `TOD_PRICE_IN` for each byte of the request's body and 1,024 more, and `TOD_PRICE_OUT` for each of
  2,000 tokens: the most that one call is charged (`quote`, `crates/tod-model-cli/src/lib.rs`; read in the code).
- **A spent share** prints no line of its own. The project's source line stands at `state=busy` with `pending` above 0,
  and behind the eighth grant of a task an alert, `alert kind=restarts subject=<task id>`, names it. The other projects'
  bundles are worked meanwhile (an outside play).
- **A path word that moves.** Change a word only where the drain reads 0, by point 5, and move each sender to its
  project's new path in the same change. Behind a swap with a session dead and its bundle undone, the second post was
  worked and charged under the other project, and no start, word or answer told of it (an outside play).
- **One failure that several projects post** is one session, and one share pays, where the first one's report stands
  confirmed: with no backlog that of the first post, else mostly that of the label, a hash of the name, that sorts
  first, 26 of 30 on a root of two (an outside play). With no report each later one has a session (ticket 606, SL7).

## What was measured

An *outside play* is one run on one host by a reader that built none of the service, with a made provider and a test
agent in the place of a session's program. All are of 29 December 2026: at `92e8ff88e7e2`, but the share under two
reservations at `0202098278b6` and the refusals at `2fd956c5420e`. No figure is a bound. **Not played:** this page as a
whole; the acts of the table and the start with the earlier value; the copy laid back; a real provider, agent or sender.
