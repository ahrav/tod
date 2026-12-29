# The way back from a configured root

## The state

The deployment serves from a configured root and is to serve again from the root that it kept aside. *The entry* is
`docs/decisions/550-a-service-configured-for-the-agent-holds-two-sources-and-ano.md`. A service is *configured* where
one of the entry's nine names is set in its environment. The table "The nine names" of
`docs/decisions/550-the-agent-s-names-the-construction-site-and-its-working-figu.md` lists them. *The new unit* serves
`<new>`, configured. *The standing unit* is the unit of the root kept aside, `<root>`, and it is stopped.

Or a start ended at status 1 with this line (`capped`, `crates/tod/src/serve/wire.rs`), where `<cap>` is the stored cap
in billionths of a dollar and `<data>` is that of `<new>`. Then set the names and go to the end of point 1, which reads
it. Where `unread` stands in the place of the cap, take step 1 on the unit that made the start, and stop.

    tod serve: stores: <data>/records: TOD_SPEND_CAP is unset or differs from the stored triage cap, <cap>

`README.md` says how to read `<root>`, `<data>`, `<unit>`, *status* and *stop*. *The first procedure* is
`a-start-refused-by-the-word-rows.md`, and *step N* a step of it. *The copy page* is `a-copy-of-the-data-directory.md`.
*The document* is the answer of `GET /v1/health`. Run on each root the `tod` that its own unit starts, since the two can
be two builds.

`systemctl show -p WorkingDirectory <unit>` prints `<root>` for the standing unit and another directory, `<new>`, for the
new unit. At anything else, stop. Step 1's last command on the standing unit prints `MainPID=0` with
`ActiveState=inactive` or `ActiveState=failed`. At `ActiveState=activating` something starts it: hold that off, and take
step 1 on it.

Then read the following in the deployment's record, ahead of act 1 of point 2, while the new unit still serves. Stop
where one is not so or the record does not say: nothing is changed yet. No landed line gives a command for any of them.

- *The names.* The standing unit has none of the nine names set and no `TOD_PROJECTS`, since a start with that name and
  none of the nine is refused (`docs/decisions/605-a-project-is-a-scope-and-a-source-cursor-below-the-triage-ro.md`).
  The new unit has its names, with `TOD_SPEND_CAP` as at its first configured start: "a root keeps the cap of its first
  configured start" (the entry).
- *The pause.* The configured root is not paused. A paused service claims no task, so point 2 would not end. Whoever set
  the pause decides on its end.
- *What a session can read.* The root kept aside, and each copy that stands beside the data directory of `<new>`, is
  below a home or under another user. Point 2 starts sessions. A session's unit hides `<new>/var/tod/data` and no copy
  beside it (`Launcher::new`, `crates/tod/src/serve/launch.rs`), and a session can read "every other file that the
  service's user can read" (`docs/decisions/551-a-triage-session-is-handed-the-prompt-and-three-typed-values.md`).
- *The user of the root kept aside.* A start refuses a data directory of another user than its own (`kept`,
  `crates/tod/src/serve/setup.rs`). Where a part of `<root>/var/tod/data` belongs to another user than the standing
  unit's, the record says what hands it back. Point 4 does so, and not before.
- *A boot.* What keeps the standing unit off and what lifts that, and what keeps the new unit off from act 4 of point 2
  on, with the starts of points 2 and 3 still possible.
- *The compare and the senders.* Who makes the compare of point 4, and how. What stops each sender, what sends chosen
  bodies alone, and what holds the others back. From act 1 of point 2 the senders stand stopped, and from act 4 no unit
  serves until the compare is made.

## Set the names

For `<new>`, by the command of the first procedure:

    data=$(realpath -e "<new>/var/tod/data") && at=$(date -u +%Y%m%dT%H%M%SZ) && test -d "$data/records" && echo "$data $at"

Good end: status 0 with one line, the path and the time. Write both down. "Set the names" of the first procedure says
what to do at any other end and in a new shell.

Where the host restarted ahead of the start of the standing unit (point 4), take step 1 on both units and stop. Behind
that start, take step 1 on the new unit alone and the two reads of step 7 on the standing unit. Stop where you cannot
tell which unit is to serve.

## 1. The root that serves, and the order

The root kept aside is the one that serves: "An unconfigured start still serves the root kept aside." (the entry). No
word moves an event from one root to another.

**Make no start with no configuration on `<new>`,** and no word and no start of an earlier build, ahead of the good ends
of the copy and its read back (point 2). Where you cannot hold that order, never make that start. No step of this page
needs it.

- *What the start does.* It ends at status 1 with the line of "The state", and it changed `spool/spool.db-shm` (played).
  Where the log of the record store or of the spool still holds bytes it empties that log too (`validate`,
  `crates/tod-store-sqlite/src/lib.rs`; `empty_log`, `crates/tod-intake-spool/src/lib.rs`; read in the code). A read
  back against a copy taken ahead of that start then ends at status 1. For a start that ran between the copy and the
  read back, point 3 of the copy page says: stop, and keep the copy.
- *What it leaves.* `health.json` reads `unhealthy` with the reason `stores`, and the next `tod status` prints
  `service status=unhealthy reason=stores ...` at status 0 on a root whose stores are sound (played, 26 of 26). In a
  unit with a restart policy `systemctl start` ended at status 0, the journal held the line five times and the unit
  ended `failed` (played, two rows).
- *An earlier build.* Its start and its `tod status` refuse a configured root too (the entry). The word of a build of
  `113fb88ee126`, a commit ahead of the configured service, ended at status 1 with the line below on each of three
  configured roots, and it changed six files of the spool and the record store. The word of `c68eefe9b67e`, the build
  whose service had made the roots, then ended at status 0 with the same `pending` (measured). No start of the earlier
  build was run.

      tod status: the stores did not open: stores: <data>/records: the store holds another count of source cursors than one

**Where the line of "The state" brought you here,** take step 1 on the unit that made the start. A start by hand has no
unit: see that its process has ended and that nothing starts it again. The start ran with names or a cap that are not as
the record has them. No landed line sets a unit's names, so hand the line over to whoever owns the deployment, who
decides which root is to serve. Then, once the new unit's names and its cap are as the record has them:

- *The configured root serves on:* read "What a session can read" of "The state" in the record, and stop where it is not
  so. Then take step 7 on the new unit, until it has started healthy. This page ends there. The standing unit stays
  stopped, and nothing is sent again.
- *The way back:* the reads of "The state", and then point 2. A start that was refused ahead of any copy does not bar
  the copy of point 2 (not played).

At the same line again, at either start, stop.

## 2. The senders stopped, the drain and the copy

Take this point ahead of any resend. A sender that has read no answer, or whose bundle seems to hang, sends nothing
again before point 4.

1. Stop the senders. No landed line stops a sender: the deployment's record names each one and what stops it. Where it
   does not, stop.
2. Start the new unit once more, by step 7. Where the unit runs already, take the two reads of step 7 alone.
3. Wait for the drain: in the document of the running service, the member of `sources` whose `source` is `triage` reads
   `pending` 0 and `unread` 0. No landed line gives a command that reads the document: the deployment's record names
   what does. Do not wait for `intake`: a configured service binds no task to its events, so its `pending` does not
   fall.
4. Take points 1 to 3 of the copy page, with `<new>` and the new unit in the place of its `<root>` and `<unit>`. Its
   point 1 stops the new unit by step 1: from there on keep that unit off at a boot too, as the record names it.
   - Status 0 of its closing word, with `paused=no` on the line that opens with `status at_ms=`: go on with point 3 of
     this page, in the place of the start that the copy page names there.
   - Status 0 with `paused=yes`: someone else set a pause. Stop, and leave its end to whoever set it.
   - Its lines ask for one start ahead of a new copy: make it only where the record shows what "`pending` above 0" of
     point 3 asks for.
   - Its lines lead to step 6 of the first procedure: stop ahead of it. A laid copy lacks the tasks done since it was
     taken, so the compare would send their bodies a second time.

No measured row bounds the wait of act 3: set a longest wait ahead of act 2. At its end go on with act 4, whatever the
document reads and also where nothing reads it, with the senders still stopped. Point 3 is the typed read, and it takes
the drain once more where a bundle is left. A stop that comes too early can cost a further session of each undone
bundle.

Played, on a root stopped while one session hung:

- *Sent at once,* the bundle whose session was charged had a task on both roots, 1 of 1 in each of two plays.
- *Held, and drained by the second start,* 9 of 9 bundles were done on the configured root, with 0 second tasks and 0
  acknowledged ids with a task on neither root, in two plays. The price was a second session of the bundle that hung.

Played, two rows: a process killed with a session at work was started again by the manager and drained the same way.

## 3. The typed read behind the stop

One `tod status` on the stopped root does not tell that it is drained. The entry: "The `spool` line of `tod status` is
of `intake` alone." On 15 of 216 stops of a fresh configured root the word ended at status 0 with no alert, its line
`source=triage` held `state=quiet` and `pending=0`, and its `spool` line held `unread=0`, while one acknowledged bundle
stood undone. On 56 of the 216, those 15 among them, it counted too few (played). Four landed words in this order are
the read:

1. `env -u TOD_FRONT_FOR tod pause "$data"` on the stopped root. Good end: status 0 with `paused=yes`.
2. Step 7 on the new unit, until it has started healthy. A paused service takes its spool in and claims no task
   (`Stepper::step`, `crates/tod/src/serve/run.rs`). Write down the `started_at_ms` of its `health.json`. Where
   something reads the document, wait there for `unread` 0 on the row `triage`, up to your longest wait. Where it stays
   above 0, take step 1, leave the root paused, and stop (not played).
3. Step 1 on the new unit.
4. `env -u TOD_FRONT_FOR tod status "$data"`, directly behind that stop. Good end: status 0, `paused=yes` on the line
   that opens with `status at_ms=`, and `state=paused` with `pending=<n>` on the line `source=triage`.

At `state=stale` in act 4 the read tells nothing: `stale` stands ahead of `unreadable` and of `paused`, so it can hide a
take-in that failed, whose deliveries `<n>` does not count. A sound root reads so too, once more than 60 s have passed
since the source's last check. Take acts 2 to 4 again, once, with the root still paused, and at a second `stale` stop.
(`STALE_AFTER_MS`, the bound that the set-up stores for the source, `crates/tod/src/serve/setup.rs`;
`Kernel::intake_health`, `crates/tod-kernel/src/intake/mod.rs`; `SourceState::of`,
`crates/tod-kernel/src/operator/status.rs`; read in the code, not played.)

`<n>` counted every undone bundle, 49 of 49, with no provider call (played). The line holds no id.

- **`pending=0`:** the root is drained. Go on with point 4. The root stays paused until `tod resume`.
- **`pending` above 0:** the root is to run sessions again. Read two things in the deployment's record first. Where one
  is not so or the record does not say, leave the root paused, and stop.
  - Nobody else said a pause since the closing word of point 2, so the one that stands is this page's own.
  - The copy that point 2 took, and each other copy beside `data`, is out of a session's reach, as "The state" asks. No
    landed line moves a copy. One that stands elsewhere had the flush and the read back of the copy page at that place,
    and the record names it.

  Then run `env -u TOD_FRONT_FOR tod resume "$data"`. Good end: status 0 with `paused=no`. Set a new `at`, write it
  down, and take point 2 again from its act 2, with the senders still stopped. Take this branch once, since each further
  start can pay for a further session: at a second count above 0 leave the root paused, and stop. This order was not
  played.
- **`paused=no`** in act 4: stop.
- **Any other end** of a word: read its line by "The line of a refusal" of step 5. Behind the end of a holder run the
  same word again. At every other line stop.

## 4. The compare, and the stop

**Stop here, send nothing again and take no first configured start.** What is owed is a compare of each sender's
acknowledged ids with the keys of the configured root. No landed line prints a key or reads a sender's record, so this
page gives no command for it: hand it to whoever owns the deployment. Hand over with it each other id that a sender
posted to the configured root, and for every id its feed and the answer that the sender read. The new unit stands
stopped with its root paused, and the standing unit stands stopped. This page starts neither of them before the compare
is made, and it holds no act for a compare that cannot be made: the deployment's owner decides.

What the play compared, by its own read of both roots:

- *To be sent:* the body of each acknowledged id that holds no done task on the configured root. The bodies held under
  `intake` are among them.
- *Not to be sent:* each body whose id holds a done task there, also where its sender never read the answer.

Set three kinds apart ahead of both lists, since no row tells of them. Hand their ids over with the compare, and send
none of them before the deployment's owner decides.

- A body for which its sender read neither 202 nor 400, such as no answer, 403 or 503, and whose id holds no done task
  there. Behind a 503 the delivery can stand or be absent
  (`docs/decisions/219-the-four-endpoints-what-each-answer-promises-and-the-sender.md`, *the endpoints' file*). A body
  answered 400 is refused for good.
- A body whose task was cancelled there.
- The bodies of an id that two different bodies were posted under, such as one that stands there under both `triage` and
  `intake`. "A key is unique inside its source" (the entry), and a done task of one body tells nothing of the other,
  which the root can hold, have dropped or never have stored. Two feeds can share an id, and a `dst` id can come first
  with a body that is held and then with a bundle. The standing root keeps one event for an id across all feeds, so it
  drops the second of the two.

The word's line `source=intake` holds the count of the bodies held under `intake`, `pending=5` for five of them
(played). No word prints their ids. The compare does not tell a bundle that no session touched from one whose session
was charged, so points 2 and 3 stand ahead of it.

Behind the compare, and not before:

1. Where the record keeps `<root>` under another user, hand it back to the standing unit's user as the record says. No
   landed line gives a command for it (not played).
2. Read the stop again, since no time bounds it, with `data` still that of `<new>`:
   - step 1's last command prints `MainPID=0` with `ActiveState=inactive` or `ActiveState=failed` on both units;
   - `health.json`, by step 7's second command, holds the `started_at_ms` that you wrote down last in point 3;
   - `env -u TOD_FRONT_FOR tod status "$data"` prints `paused=yes`;
   - the record shows each sender stopped since act 1 of point 2, and the new unit kept off at a boot.

   At anything else the compare counts no more: stop, and hand over that it has to be made again, behind points 2 and 3
   where the root was not paused. This read narrows the time in which an arrival goes unseen, and does not end it.
3. "Set the names" for `<root>`: the command above with `<root>` in the place of `<new>`. Write both values down. From
   here `data` names the root that serves, so say no `tod pause` with it.
4. `env -u TOD_FRONT_FOR tod status "$data"`, by the `tod` of the standing unit. Good end: status 0 with `paused=no`,
   with `pending=0` on the line `source=intake` and with `unread=0` on the `spool` line. `state=stale` is no bad end
   here, since the root stood aside. At `paused=yes` or a count above 0 stop, and hand the lines over. A paused service
   reads healthy, answers 202 and claims no task, and whoever set the pause decides on its end. Undone work of this root
   would run at the start, outside the compare. At any other end stop (not played).
5. Lift what keeps the standing unit off at a boot, as the record names it. Then take step 7 on the standing unit, until
   it has started healthy.
6. Send to the standing unit the bodies that the compare names, with those set apart that the deployment's owner decided
   to send, and no other. No landed line sends a body: the deployment's record names each sender. Good end: the answer
   202 for each body. It says that the body is durable, and not that it ran (the endpoints' file). A body answered 400
   is refused for good: hand its id over. At any other outcome the sender sends that body again under the same `id`, and
   the root drops a repeat (the same file).
7. A sender sends each event again by itself until it has read 202 or 400 (the same file), so also one that the
   configured root answered 503 or 403. Let a sender run again only where the deployment's record shows that it holds
   back the bodies that are not to be sent and those not yet decided. Every other sender stays stopped: hand it over.

Played, eight rows with a full drain. Without the compare 5 of 5 bodies held under `intake` had a task on neither root
(four rows), and 3 of 3 bundles whose answer the sender had not read were handled twice (two rows). With it both counts
were 0, and neither root's word marked a second task. 60 of 60 held bodies sent to the standing unit were done at the
first read (two rows).

## 5. The end

The configured root stays paused by the first word of point 3, as act 2 behind the compare read it, and its unit stays
stopped, at a boot too. No landed line gives what keeps a unit off: the deployment's record names it, as "Which root
serves" of the copy page has it. `tod resume` lifts the pause, so do not say it on this root.

Played: with the root not paused, one start by hand ran 3 of 3 bundles that had gone to the standing root and charged
each, in two plays. With the root paused, the unit read `healthy` with `triage` in the state `paused` and ran none in
about 54 s, in two plays.

## Cleanup

Point 2 leaves a copy beside the configured root's data directory. "Cleanup after recovery" of the first procedure says
how it is kept and removed, on the owner's recorded word alone. Its command builds the path from `data`, so set the
names for `<new>` again first. It does not reach a copy that stands elsewhere: keep that one. While a copy stands, a
start of the new unit with no pause needs the record that "`pending` above 0" of point 3 asks for. This page gives no
removal of the configured root.

## What was measured

*Played:* an outside play of 28 December 2026 at `a61af22a016d` on one host with XFS, by a build with the feature
`agent`. The play's test program started the service's library entry in units of the user's manager with
`Restart=on-failure`. The provider was a stand-in that calls nothing, and the agent was the repository's test agent.
Each session ran under `TOD_SESSION_TEST_NO_UNIT` with no unit. Where one ran again, each working place had been emptied
with the unit stopped, as a session's unit leaves it. The standing service was the same library entry with no name set.
A row is one run where it gives no count, and no figure is a bound. Beside the rows that the text marks:

- **The landed commands.** Each ended as its line says: 108 of 108 in the four plays with the compare and a full drain,
  27 commands a play, and 158 of 158 in four plays of a copy laid back by step 6. Four acts had no line in the pages as
  they stood: the drain read on the row `triage`, the compare, the hold of a resend, and the start of the standing unit
  on the root kept aside.
- **The word behind a stop (point 3).** The shares 15 and 56 of 216 are of one timing: three bundles a stop and sessions
  about 60 ms apart. On a root with no configuration the word's `pending` and `unread` summed to the undone ids in 120
  of 120 stops. 30 of these had an undone id, and none had one in the spool alone.

*Measured* (point 1, the word of an earlier build): one outside measurement of 28 December 2026 on one host, aarch64 and
XFS, each of the three roots once.

*Read:* the lines of today's binary and the places in the code, at `1fd9b06ac0a4`.

**Not played:** the page as worded; the compare by a landed word; the branch of point 3 above 0; `tod resume` on the
kept root; a pause said through the running service; a root that holds a project's source; a session's unit, and so what
a session can read beside `data`; a read that ends at `stale`; a root kept aside that is paused, undrained or under
another user; a stop that changed ahead of the start of the standing unit; a body of the three kinds set apart; a real
provider, agent or sender; the default build's binary as the standing service; the system's manager; a read of the
holders with root's rights; a boot.
