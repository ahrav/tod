# A first start that raises the record store

## The state

The unit's program is to change from a build whose `tod version` prints `form_level=2`, *the earlier build*, to one that
prints `form_level=3`, *the new build* (`main`, `crates/tod/src/main.rs`; played). The first start of the new build
raises a standing record store from level 2 to 3. A word leaves it at 2, and no binary lowers a level.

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

No command of `tod` makes that call or reads a row's holds (`Line`, `crates/tod/src/cli.rs`), so these lines give none.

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
  `records_layout=4` (played). Behind the first procedure, and behind the end of a holder that may have written,
  the copy of point 3 can lack what the root took in since: keep it, and begin again at point 2 with a new `at`, ahead
  of a further word. "Every word" then counts from the new stop. Behind the end of any other holder run this word again.
- **Any other end:** stop.

Behind the good end, and ahead of point 5, take two more reads and write their ends down. At a bad end of either, stop
ahead of the raise:

- Check 1 of step 5 on `<data>`, behind the first command of step 4 in this shell. At a failed check the root did not
  read sound, so the copy of point 3 is not one that step 6 asks for. A good end judges no copy, and it reads neither the
  blob store nor the spool.
- The room for a laying: where step 6 says that act 3 writes every byte, its comparison of `df -h` with `du -sh`, with the
  copy of point 3 as `$copy`. It keeps no room free, so step 6 reads it again.

## 5. The first start

**This start cannot be taken back, and a refused one counts as raised too.** Behind it the one way back is point 7, which
loses everything committed behind the copy. Where the raise is to wait, say so here, behind the good ends of point 4:
leave the unit's program as it is and start the unit by step 7 (not played). A later raise begins at "Set the names".

Change the unit's program to the new build. No landed line gives that command: read that the `version` of the `tod` that
the unit starts prints `form_level=3`. That is the program that the manager holds for the unit, and an edited unit file
counts only once the manager has loaded it (`daemon-reload`, `systemctl(1)`). Then start the unit by the commands of
step 7, and read it as started healthy there. These lines write no start by hand.

- **Started healthy:** the start has raised the store (`open`, `crates/tod/src/serve/setup.rs`), and the procedure ends
  here, with "Cleanup". Points 6 and 7 are for an earlier build on this root.
- **Refused:** stop the unit by step 1. Read the line as point 4 reads the word's, and start again by this point behind
  the act. Take no new copy for point 7, since it would be of a root that counts as raised. The copy aside of the first
  procedure's step 3 is still taken where the line leads there.

A refused start can have raised the store, by the entry:

> A start that is refused behind the record store's open, at the spool, the blob root or the listener, or that is killed
> behind the raise's commit, has raised the store, so the copy of the data directory is taken ahead of the first start
> attempt.

In the play a start refused at the listener left `store form_level=3`. So from the first start of the new build on,
treat the root as raised, whatever the start answered. A refusal need not tell whether the raise ran. The new build's
status word tells it by `form_level` where it prints its `store` line: at status 0, and it can at status 1 too (`status`,
`crates/tod/src/operator.rs`). What it tells changes no act here.

## 6. The earlier build on a raised, stopped root

A start ends at status 1 with the first line. `tod status` and `tod replace-spool` end at status 1 with the second, and
`tod pause`, `tod resume` and `tod cancel` with the third, each with its own word for `<word>`. The lines were read at
`42252c27a131`: the `Display` of `stores::Error`, `crates/tod/src/stores.rs`, behind the openings of `main`,
`crates/tod/src/main.rs`, of `said`, `crates/tod/src/serve.rs`, and of `Refusal::new`, `crates/tod/src/serve/health.rs`.

    tod serve: stores: <data>: the record store's form level 3 is newer than this binary's form level 2
    tod <word>: the stores did not open: stores: <data>: the record store's form level 3 is newer than this binary's form level 2
    tod <word>: the stores did not open: the record store's form level 3 is newer than this binary's form level 2

In the play the five words changed no file of `<data>`, and the start changed `health.json` alone. Behind any of these
lines stop the unit by step 1. Then take point 5 again where the new build is to run, or point 7 where the earlier one
is.

## 7. The way back, by the copy alone

Take this point where the deployment goes back to the earlier build. The entry says: "Everything committed behind the
copy is lost with the rollback. A copy of the record store alone is not enough, since a start compares the stored cursor
with the spool." These lines give no other way back.

1. Stop the unit by step 1.
2. Change the unit's program to the earlier build, ahead of act 5 of step 6: the removal of the mark can be the start,
   and a start of the new build raises the laid copy. No landed line gives that command: read that the `version` of the
   `tod` that the unit starts, as the manager holds it (point 5), prints `form_level=2`.
3. Take step 6 as it stands, with the copy of point 3, behind the stop that point 3 of `a-copy-of-the-data-directory.md`
   puts ahead of step 6. Where it says "at the refusal", read "at the stop of item 1 above". Its status word, by the
   earlier build, prints `store form_level=2` (played).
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

**Not played:** this page under a unit; a fed root; a start that served; the flush session; the room check; a served root
beside a kept copy by reference, and the room it takes; a removal; the reads of point 2 ahead of the stop, and the two
behind the good end of point 4; a start of the earlier build behind the new build's word; step 6's two `sqlite3` reads,
its pause, resume and cancels; the way back with the keys counted; the drain; a kill behind the raise's commit; a refusal
at point 4; a read of the holders with root's rights.
