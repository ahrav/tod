# A configured root gains projects

## The state

The root `<root>` is served configured (`tod status` prints a line `source=triage`) and is to hold its first project or
one more. Or a start ended at status 1 with a line on `TOD_PROJECTS`: set the names, and go to "The refusals".

A *project* is one repository, named `<owner>/<name>`. `TOD_PROJECTS` in the unit's environment names each one with its
share of `<cap>`, the root's `TOD_SPEND_CAP`. A start *gains* each named project that the root lacks
(`docs/decisions/605-a-project-is-a-scope-and-a-source-cursor-below-the-triage-ro.md`).

`README.md` says how to read `<root>`, `<data>`, `<unit>`, *status* and *stop*. *The first procedure* is
`a-start-refused-by-the-word-rows.md`, and *step N* a step of it. *The copy page* is `a-copy-of-the-data-directory.md`,
*the first start's page* `a-first-configured-start-on-a-fresh-root.md`, and *the way back's page*
`the-way-back-from-a-configured-root.md`. *No line* marks an act for which no landed line and no code gives a command:
read ahead of point 3 what the deployment's record names for each, and stop where it does not say.

## Set the names

    data=$(realpath -e "<root>/var/tod/data") && at=$(date -u +%Y%m%dT%H%M%SZ) && test -d "$data/records" && echo "$data $at"

Good end: status 0 with one line, the path and the time. Write both down. "Set the names" of the first procedure says
what to do at any other end, in a new shell and where the host restarted.

## 1. What no word undoes

A project's name and its share stand for the life of the root: no word of `tod` takes a project out, renames it or
changes its share. A mistyped name that passes the form is a project for good, and so is a share of 3 where
3,000,000,000 was meant. Such a project keeps one of the root's 8 places and its share of `<cap>`, which no later entry
can use, since the value names every stored project and all shares are summed. The way back is the copy of point 4, at
the price of what the root accepted, reported and spent since.

## 2. The entries

`TOD_PROJECTS` holds 1 to 8 entries split at single spaces, each `<owner>/<name>:<share>` or
`<owner>/<name>:<share>:<word>` (`judged`, `crates/tod/src/serve/projects.rs`):

- `<owner>` and `<name>` are 1 to 100 bytes each of ASCII letters, digits, `-`, `_` and `.`.
- `<share>` is in billionths of a dollar: a whole number from 1, no sign or leading zero. All shares sum to at most
  `<cap>` less what the triage root (the scope of the source `triage`) spent and reserved. What prints it now: no line.
- `<word>` is 1 to 64 bytes of lowercase letters, digits and `-`, and `/v1/intake/<word>` is that project's path. With
  two entries or more at most one has no word, and its path is `/v1/intake`.

The value names every project that the root holds already, each with its stored share. The standing entries are the
unit's own value, by the read of "What a start will receive" of the first start's page. Where the deployment's record
lacks a stored share, leave that entry out: the start of point 5 is then refused with no record of the stores changed,
and the line `TOD_PROJECTS lacks <entries>, which the root holds` prints it as `<owner>/<name>:<share>`. No line prints
a word, since none is stored. Type each entry once, and compare it with the repository's own name, letter for letter and
case for case. What sets the value in the unit's lines: no line. Set it behind point 4 alone, since any start with it
gains the project. Where that changes the unit's own file, "The host's readings" of the first start's page are owed
again ahead of step 7.

## 3. The senders stopped, and the drain

What stops each sender and keeps it off until point 7: no line. Set a longest wait, and read the drain by act 3 of point
2 of the way back's page. Go on with point 4 once it reads 0, or at the end of the wait, whatever it reads. A root with
an undone bundle under a spent share never reads 0. A stop inside a provider call charges one whole reservation on that
call's share, or on the triage root where no project stands, and the start works the bundle (not played).

## 4. The unit stopped, and the copy

Take points 1 to 3 of the copy page as they stand, the stop of step 1 in them, to status 0 of its closing word: the
start named there is that of point 5 here. Take this copy ahead of **each** start that gains a project.

## 5. The one start with the name set

In this order: take what point 10 of the first start's page asks of each copy, since sessions run behind this start; set
the value; compare it by "What a start will receive"; take step 7. Good end: started healthy, as step 7 has it.

**The refusals.** Each ends the start at status 1. Take step 1 ahead of the act, since a restart policy can start the
unit again. The first six open with `tod serve: agent: TOD_PROJECTS: ` and come ahead of any path, so `health.json` is
of an earlier start. The others open with `tod serve: stores: <data>/records: ` and come behind the bind of the
listener, so `health.json` is of this start: `unhealthy` with the reason `stores` (`wire`,
`crates/tod/src/serve/wire.rs`; `served`, `crates/tod/src/serve.rs`). At each refusal first compare the share and the
word of each stored project with the value ahead of the change, and change a new entry only where those are right.

| The rest of the line | The act |
|---|---|
| `outside its form` | The line names no entry. Compare each one with point 2, with no space at either end of the value. |
| `more than 8 entries` | Take out entries that the root lacks. |
| `one name twice` | Take out one of the two. A stored project keeps its stored share. |
| `the shares sum to more than TOD_SPEND_CAP` | Lower the share of a project that the root lacks. |
| `two entries with no path word` | Give a word to each project that the root lacks. |
| `one path word twice` | Give another word to a project that the root lacks. |
| `the share of <name> in TOD_PROJECTS differs from the stored cap, <share>` | Set that entry to the printed `<share>`. |
| `TOD_PROJECTS lacks <entries>, which the root holds` | Add each printed entry, with its word from the deployment's record. |
| `the shares of TOD_PROJECTS and the triage root's spend, <spent>, sum to more than its cap, <cap>` | Lower the shares of projects that the root lacks, until all sum to at most `<cap>` less `<spent>`. |
| `the commit of the projects of TOD_PROJECTS has an unknown outcome, and the root may hold them` | With the unit stopped, run the word of point 6. A project whose two lines stand is held for good, and the same value started again gains the rest (not played). |

Behind the act take this point again, and point 4 first, with the senders stopped, where this gain has no copy. At the
same line and name again, and at every other line that names `TOD_PROJECTS` or a project, such as
`the store refused the commit of the projects of TOD_PROJECTS`, stop. In an outside play over four of these lines the
start changed no record of the stores. Behind each line of the table but the last the root serves on by step 7 with the
earlier value (not played).

## 6. What is read behind it

Stop the unit by step 1, run the word below, and start it by step 7. Or say `tod status "${data:?}"` beside the running
service, by act 3 of point 2 of the way back's page.

    env -u TOD_FRONT_FOR tod status "${data:?}"

Good end: status 0 with two lines for each project of the value. One opens with `source=<label>`, where the label is
`p-` and 24 hexadecimal digits. The other opens with `spool source=<label>` and ends with `project=<owner>/<name>`.
Compare each name once more: at a wrong one take "The way back" ahead of point 7, while no sender has posted. At any
other end read the line by "The line of a refusal" of step 5. A project's share and its spend: no line.

## 7. The senders' turn

A sender posts to its project's path. Where every project has a word, `POST /v1/intake` answers 403. What binds and
starts a sender: no line. A delivery from ahead of the first gain, sent again, is a second event (ticket 606's entry).

## The way back, and the cleanup

Stop the senders, set the names again, and take step 1 and then step 6 with the copy of point 4: step 6 says what is
lost, and it pauses a configured root. Between that step and step 7 set `TOD_PROJECTS` back to the value ahead of the
gain, or take the name out where there was none, and read it by "What a start will receive": a start with the later
value gains the projects again. Good end: the `tod status` of step 6 prints no line of those projects, and the start
reads healthy. `tod resume` lifts the pause, on the word of whoever owns the deployment. "Cleanup after recovery" of the
first procedure keeps and removes the copy, on that owner's recorded word.

## What a deployment decides

- **The size of a share.** One death of the service inside a provider call charges that call's whole reservation on the
  project's share, once, so it can spend a share under two reservations. Take a share of 50 reservations of a call or
  more: at 50, five deaths in three orders cost five of the fifty, and no reservation was charged twice (outside plays).
- **A spent share** prints no line of its own. The project's source line stands at `state=busy` with `pending` above 0,
  and behind the eighth grant of a task an alert, `alert kind=restarts subject=<task id>`, names it. The other projects'
  bundles are worked meanwhile (an outside play).
- **A path word that moves.** Change a word only where each project's source line reads `pending=0` and each spool line
  `unread=0`, and move each sender to its project's new path in the same change. Behind a swap with a session dead and
  its bundle undone, the second post was worked and charged under the other project, and no start, word or answer told
  of it. At 0 a delivery sent again cost neither share, and a new one to the unchanged path was worked on the other's
  share (outside plays). A held body sent again to the unchanged path is a second event under `intake`.
- **One failure that several projects post** is one session, and one share pays: with no backlog that of the project
  whose post came first, and under a backlog mostly that of the one whose label sorts first, 26 of 30 on a root of two
  (an outside play). A label is a hash of the name, which no deployment chooses.

## What was measured

An *outside play* is one run on one host by a reader that built none of the service, with a made provider and a test
agent in the place of a session's program. All are of 29 December 2026: at `92e8ff88e7e2`, but the share under two
reservations at `0202098278b6` and the refusals at `2fd956c5420e`. No figure is a bound.

**Not played:** this page as a whole; the acts of the table; the way back; a real provider, agent or sender.
