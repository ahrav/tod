# A first start that raises the record store

## The state

The unit's program is to change from a build whose `tod version` prints `form_level=2`, *the earlier build*, to one that
prints `form_level=3`, *the new build* (`main`, `crates/tod/src/main.rs`; played). The first start of the new build
raises a standing record store from level 2 to 3. A word leaves it at 2, and no binary lowers a level. Where a front or a
reader of the reports is to change with the build, points 1 and 8 of `a-deploy-of-a-new-build.md` hold beside this page,
point 1 there ahead of the stop of point 2 here.

*The entry* is `docs/decisions/528-the-spend-record-rises-to-form-level-3-for-a-hold-s-call.md`, which holds these
rules. *The first procedure* is `a-start-refused-by-the-word-rows.md`, and *step N* a step of it. `README.md` says how
to read `<root>`, `<data>`, `<unit>`, *status*, *the read of the holders* and *stop*.

## Set the names

    data=$(realpath -e "<root>/var/tod/data") && at=$(date -u +%Y%m%dT%H%M%SZ) && test -d "$data/records" && echo "$data $at"

Good end: status 0 with one line, the path and the time. Write both down. "Set the names" of the first procedure says
what to do at any other end, in a new shell and where the host restarted.

## 1. The drain

The entry says:

> An operator drains the scope's holds on the earlier binary, ahead of the first start that raises the store, until each
> spend row's level 1 length plus one byte for each hold left is at most `MAX_BODY_LEN`. There a settle writes level 1.
> A dead run's hold needs a call of `Kernel::settle_spend` there, and no command of `tod` makes one. A start raises the
> store whatever the length of its rows. A store with no provider wired holds no hold: the peer that `tod serve` wires
> asks for no model call and no provider call, and `reserve_spend` has no caller outside the tests.

No command of `tod` makes that call (`Line`, `crates/tod/src/cli.rs`), so these lines give none. On a root with a source
`triage` the status word of the new build prints the sum of a row's holds as `reserved_billionths=` on a `spend` line, at
point 4. On a root of `intake` alone, and by the earlier build, no such line stands, which says nothing of a hold.

- **A store that only the service of `tod serve` wrote** holds no hold, by the last sentence, which holds at both builds
  (`FixedPeer`, `crates/tod/src/serve/peer.rs`). Go on with point 2.
- **Any other store:** no landed line gives a command. Read the deployment's record of what wrote the store. Stop where
  a provider was wired, or where the record does not say. Otherwise go on with point 2.

## 2. The stop

While the unit still runs, read what the way back of point 7 needs. At a bad end here the raise waits, and the unit stays
as it runs:

- The `version` of the new build's `tod` prints `form_level=3`. That of the earlier build's prints `form_level=2`, at a
  path that the change of the unit's program does not replace. No landed line says where a deployment keeps either.
- The first command of step 4 reaches its good end, since step 6 reads the laid root by the same `sqlite3`.
- The reads that point 1 of `a-copy-of-the-data-directory.md` gives ahead of the stop reach theirs.

Then take step 1 as it stands, to its good end, and keep the unit stopped until point 5.

## 3. The copy

Take points 1 to 3 of `a-copy-of-the-data-directory.md`, with the names set above, ahead of the first start attempt and
of every word, on the two grounds of its point 1. The entry asks for a copy of the whole data directory, "taken with the
service stopped and every connection to the store closed". Its record ends with the ends of point 4 here.

Write its path down. With the good ends of point 4 on its record it is the deployment's own copy that step 6 asks for,
and point 7 lays it. Those ends judge no copy. Point 3 of that page also says which words to write down from now on, and
what keeps the copy as it was read.

## 4. The new build's status word

    env -u TOD_FRONT_FOR <the new build's tod> status "$data"

No landed line says where a deployment keeps that binary: read that its `version` prints `form_level=3`.

- **Good end:** status 0 with the line `store form_level=2 layout=4` (`store`, `crates/tod/src/render.rs`). The word
  leaves the level (played).
- **Status 0 with `form_level=3`:** the store was raised ahead of this start. The copy of point 3 is then of a raised
  root, and an earlier build refuses it (point 6). Stop, as at any other level.
- **Status 1 or 3:** read the line by "The line of a refusal" of step 5. One that holds `are not of one life` takes the
  first procedure from its start. Each row bars the start of point 5 until its act is done, but for the row of the
  pending layout steps, whose act is the start. None is pending on a store of the earlier build, since both builds print
  `records_layout=4` (played). Behind the first procedure, and behind the end of each holder,
  the copy of point 3 can lack what the root took in since: keep it, and begin again at point 2 with a new `at`, ahead
  of a further word. "Every word" then counts from the new stop. No read clears a holder: `F` under `ACCESS` of `fuser -v` marks a
  file open for writing, a reader by `sqlite3 -readonly` has it at the log too (measured), and a file closed since shows no row.
- **Any other end:** stop.

Behind the good end, and ahead of point 5, take two more reads and write their ends down. At a bad end of either, stop
ahead of the raise:

- Check 1 of step 5 on `<data>`, behind the first command of step 4 in this shell. At a failed check the root did not
  read sound, so the copy of point 3 is not one that step 6 asks for. A good end judges no copy, and it reads neither the
  blob store nor the spool.
- The room for a laying: where step 6 says that act 3 writes every byte, its comparison of `df -h` with `du -sh`, with the
  copy of point 3 as `$copy`. It keeps no room free, so step 6 reads it again. Where step 6's `xfs_info` prints
  `reflink=1` and its `df` prints one filesystem, the comparison is not due: write that down as the end of this read, with
  the two prints, and go on.

## 5. The first start

**This start cannot be taken back, and a refused one counts as raised too.** Behind it the one way back is point 7, which
loses everything committed behind the copy. Where the raise is to wait, say so here, behind the good ends of point 4:
leave the unit's program as it is and start the unit by step 7 (second play). A later raise begins at "Set the names".

Change the unit's program to the new build. No landed line gives a command for that change or for identifying the loaded
executable. Read the deployment's record that the manager loaded the change and the absolute path of the program it
will start. Run that program's `version`: it must print `form_level=3`. If either the record or the version does not
match, stop. Then start the unit by the commands of step 7, and read it as started healthy there.

- **Started healthy:** the start has raised the store (`write`, `crates/tod/src/serve/setup.rs`), and the procedure
  ends here, with "Cleanup". Points 6 and 7 are for an earlier build on this root.
- **Refused:** stop the unit by step 1. Read the line as point 4 reads the word's, and start again by this point behind
  the act. Take no new copy for point 7, since it would be of a root that counts as raised. The copy aside of the first
  procedure's step 3 is still taken where the line leads there.

A refused start can have raised the store, by the entry:

> A start that is refused behind the record store's open, at the spool, the blob root or the listener, or that is killed
> behind the raise's commit, has raised the store, so the copy of the data directory is taken ahead of the first start
> attempt.

`docs/decisions/623-a-refused-start-or-word-keeps-each-store-s-main-file-and-log.md` narrows that sentence. From that
ticket on, a start that the spool's open, the blob root, the sink, the registration or the stored cap refuses leaves the
level, where no layout step was pending. So does a start that the comparison of the stored projects with `TOD_PROJECTS`
refuses ahead of its writes, also where the line that it says is the listener's or another of the next list. A project
that `TOD_PROJECTS` names and the root lacks is no such refusal: the start raises the store and adds it later. These have
raised the store: any other start refused at the later log steps of the blob store and of the spool, at the connections
writer, the client's directory, the listener, the gate, the agent's set-up or the gain of a project, and one that is
killed behind the raise's commit. A line does not always tell the two
apart: a later log step prints its store's own words. The record store's own later step can fail ahead of the raise's
commit or behind it, and its line opens as the line of its open does.

A start with `TOD_TRIAGE=rule` looks at more ahead of its first write (`open`, `crates/tod/src/serve/wire.rs`). One that the
stored cap, an open wait, the registration, the projects, the client's directory, the listener or the gate refuses leaves the
level, also where a layout step was pending. A project that it gains is added behind the raise. Behind these looks a refusal
of it counts as above, and a pending layout step raises the store ahead of the sink's repair.

In the play a start refused at the listener left `store form_level=3`. The stored cap's two lines are
`the root holds intake alone, and a configured service needs a fresh root`, on a root of the earlier build, and
`TOD_SPEND_CAP is unset or differs from the stored triage cap` (`capped`, `crates/tod/src/serve/wire.rs`). At both the level
stayed at 2, on roots whose level a hand had set to 2 with no other row changed (played). A build ahead of that ticket raised the
store at both (the second played at `6841b20aeba6`). So from the first start of the new build on,
treat the root as raised, whatever the start answered. A refusal need not tell whether the raise ran. The new build's
status word tells it by `form_level` where it prints its `store` line: at status 0, and it can at status 1 too (`status`,
`crates/tod/src/operator.rs`). What it tells changes no act here.

On a stopped root of the earlier build the new build's `tod spend` ends at status 1 with
`the root holds no triage root, so no spend and no cap`, ahead of the raise and behind it. On the root whose level a hand had set `cap` was
written, and a `carry` to another figure met `the store refused the commit, and nothing was written` ahead of a raise and was written
behind one (each played so; at `32798ce13` once each by an outside operator too, in units).

## 6. The earlier build on a raised, stopped root

The process of a start ends at status 1 with the first line. Read that by step 7: `MainPID=0`, `health.json` at
`unhealthy` with the reason `stores`, and the line in the journal. `systemctl start` itself ended at status 0 on a unit
of `Type=exec`, at each refused start of the second play. `tod status` and `tod replace-spool` end at status 1 with the
second line, and `tod pause`, `tod resume` and `tod cancel` with the third, each with its own word for `<word>`. The lines
were read at `42252c27a131`: the `Display` of `stores::Error`, `crates/tod/src/stores.rs`, behind the openings of `main`,
`crates/tod/src/main.rs`, of `said`, `crates/tod/src/serve.rs`, and of `Refusal::new`, `crates/tod/src/serve/health.rs`.

    tod serve: stores: <data>: the record store's form level 3 is newer than this binary's form level 2
    tod <word>: the stores did not open: stores: <data>: the record store's form level 3 is newer than this binary's form level 2
    tod <word>: the stores did not open: the record store's form level 3 is newer than this binary's form level 2

In the play the five words changed no file of `<data>`, and the start changed `health.json` alone, on a root at rest. On
one that a kill left, the word and the start change the record store's index too (not played here). No act of this page
asks for one of them here. Their forms are those of check 3 of step 5, of step 6 and of `the-replacement-word.md`, with
the earlier build's `tod`. The first four stand here as those pages have them now, and the second play typed them without
the guard, with `"$data"`:

    env -u TOD_FRONT_FOR tod status "${data:?}"
    env -u TOD_FRONT_FOR tod pause "${data:?}"
    env -u TOD_FRONT_FOR tod resume "${data:?}"
    env -u TOD_FRONT_FOR tod cancel "${data:?}" <task id of 32 lowercase hexadecimal digits>
    tod replace-spool "$data"

Behind any of the three lines stop the unit by step 1. Then take point 5 again where the new build is to run, or point 7
where the earlier one is.

## 7. The way back, by the copy alone

Take this point where the deployment goes back to the earlier build. The entry says: "Everything committed behind the
copy is lost with the rollback. A copy of the record store alone is not enough, since a start compares the stored cursor
with the spool." These lines give no other way back.

1. Stop the unit by step 1. Where the earlier build is one ahead of the pages of the reports, acts 3 and 5 of point 9 of
   `a-deploy-of-a-new-build.md` hold too, on the readers and on the front.
2. Change the unit's program to the earlier build, ahead of act 5 of step 6: the removal of the mark can be the start,
   and a start of the new build raises the laid copy. No landed line gives that command. As at point 5, read the loaded
   change and the executable's absolute path from the deployment's record. Its `version` must print `form_level=2`;
   otherwise, or if the record does not identify the loaded executable, stop before laying the copy.
3. Take step 6 as it stands, with the copy of point 3, behind the stop that point 3 of `a-copy-of-the-data-directory.md`
   puts ahead of step 6. Where it says "at the refusal", read "at the stop of item 1 above". Its status word, by the
   earlier build, prints `store form_level=2` (played). A word of the earlier build that ended at status 1 on the raised
   root (point 6) is not replayed there.
4. Start the unit by step 7.

## Cleanup

"Cleanup after recovery" of the first procedure keeps the copy of point 3 until the recorded word of whoever owns the
deployment. Its removal ends the way back of point 7. The directory that step 6 moved is the raised root, and it is
kept, since a start ran on it. Each kept copy can take room later, as point 2 of the page of a copy says.

## What was measured

*Played:* a play of 27 December 2026 by release builds of `42252c27a131` (the earlier build) and `65c0137e8a28` (the new
build) on scratch roots of one host (aarch64, XFS, `cp` 8.32, `diff` 3.8), with no unit and no feed. No start had a key
named, so one that nothing earlier refused ended at status 1 with `tod serve: listener: the key reference: absent`,
behind its open of the stores. The rows that the text marks so, or gives as "in the play", are of this play.

*Measured* on 27 December 2026 on one host and XFS, two runs, with starts that ran the service's library entry by a test
program of their own: builds of `7ca134c7b9d6` and `7ff3483cc338` ended 48 words and 8 starts a run on raised roots with
the text of point 6.

*The second play:* on 27 December 2026 a session that built neither page played this page and the page of a copy at
`dc315488ed94`, by release builds of `42252c27a131` (the earlier build) and of `dc315488ed94` (the new build). Each act
was a script that holds the page's command. "What was measured" of `a-copy-of-the-data-directory.md` gives the counts of
both pages. The setting: one host (aarch64, one XFS volume with `reflink=1`, systemd 252, `sqlite3` 3.40.0), units of the
user's manager with `Type=exec`, the stress stage's synthetic feed, and roots of 1 to 3 MB. 136 of the acts are this
page's: 120 at the good end and 16 at another end that the page names. No quoted line differed from what a binary
printed. The text marks what it took from this play as "second play". A row is one run where it gives no count:

- **The reads ahead of the stop (point 2): 9 acts, all good,** in three passes: both `version` lines, and the first
  command of step 4 at status 0 with no line.
- **The two reads behind the word (point 4): 21 acts, all good,** in three passes: check 1 printed `ok`. `xfs_info` printed
  `reflink=1` and the copy stood on the same file system, so the comparison was not due. It was run all the same.
- **A raise put off (point 5): 7 acts, all good.** The earlier build, started behind the new build's word, read healthy
  twice.
- **The word and the first start (points 4 and 5): 18 acts, all good,** in two runs. The word ended at status 0 with
  `store form_level=2 layout=4`. The start read healthy twice, 62 s apart. The new build's word on the root stopped again
  printed `store form_level=3 layout=4`.
- **The earlier build on the raised, stopped root (point 6): 25 acts, 9 good, 16 at another named end,** in two runs. The
  five words, in the forms of point 6 with 32 zeros as the task id, and the start ended with the lines of point 6, letter
  for letter. No file of `<data>` changed, and the start changed `health.json` alone. Step 7 read the start as point 6
  says. `systemctl start` ended at status 0 at each of the 8 refused starts of the second play, on both pages, and the
  journal held `Main process exited, code=exited, status=1/FAILURE`.
- **The way back (point 7): 56 acts, all good,** in two runs. The five acts of step 6 ended at status 0, the earlier
  build's word printed `store form_level=2 layout=4`, check 1 printed `ok`, and the start read healthy twice. Of the keys
  answered 202 ahead of the copy, 1,200 of 1,200 and 1,425 of 1,425 were handled once. Of those answered behind it, 400
  of 400 and 1,000 of 1,000 were absent. One probe beside the acts said again the cancel that point 6 had refused: it
  ended at status 1 with `tod cancel: <id>: no task stands at the id`. By the arrival's time step 6 reads that line as a
  good end where the arrival came behind the copy, with the checks that it names there, and else as the end at which the
  unit stays stopped.
- **The program that the manager holds (points 5 and 7).** The manager reported the executable's path at status 0. The
  rows and the probe on a stopped unit stand on the page of a copy, as does the removal of a copy aside.
- **The `F` of `fuser -v` (point 4):** read apart on 31 December 2026, once on one host, on a made store with a reader in a transaction.

**Not played:** the lines of points 4 to 7 that changed behind `dc315488ed94`, but for those marked as played; a read of the holders with root's rights; a
host restart; a kill, one behind the raise's commit among them; a refusal at point 4, one that holds `are not of one life`
among them; a pause, resume or cancel at status 0; a refused start of the new build under a unit on this page; the drain;
the room that a kept copy by reference takes later.
