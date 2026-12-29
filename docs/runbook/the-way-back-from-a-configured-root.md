# The way back from a configured root

## The state

The deployment serves from a configured root and is to serve again from the root that it kept aside. *The entry* is
`docs/decisions/550-a-service-configured-for-the-agent-holds-two-sources-and-ano.md`. A service is *configured* where
one of the entry's nine names is set in its environment. *The new unit* serves `<new>`, configured. *The standing unit*
is the unit of the root kept aside, `<root>`, and it is stopped.

Or a start ended at status 1 with this line (`capped`, `crates/tod/src/serve/wire.rs`), where `<cap>` is the stored cap
in billionths of a dollar. Point 1 reads it. Where `unread` stands in the place of the cap, stop.

    tod serve: stores: <data>/records: TOD_SPEND_CAP is unset or differs from the stored triage cap, <cap>

`README.md` says how to read `<root>`, `<data>`, `<unit>`, *status* and *stop*. *The first procedure* is
`a-start-refused-by-the-word-rows.md`, and *step N* a step of it. *The copy page* is `a-copy-of-the-data-directory.md`.
*The document* is the answer of `GET /v1/health`. Run on each root the `tod` that its own unit starts, since the two can
be two builds.

`systemctl show -p WorkingDirectory <unit>` prints `<root>` for the standing unit and another directory, `<new>`, for the
new unit. At anything else, stop. Then read three things in the deployment's record, and stop where one is not so or the
record does not say. No landed line gives a command that reads a unit's names.

- The standing unit has none of the nine names set and no `TOD_PROJECTS`, and step 1's last command on it prints
  `MainPID=0`.
- The new unit has its names, with `TOD_SPEND_CAP` as at its first configured start: "a root keeps the cap of its first
  configured start" (the entry).
- The configured root is not paused. A paused service claims no task, so point 2 would not end. Whoever set the pause
  decides on its end.

## Set the names

For `<new>`, by the command of the first procedure:

    data=$(realpath -e "<new>/var/tod/data") && at=$(date -u +%Y%m%dT%H%M%SZ) && test -d "$data/records" && echo "$data $at"

Good end: status 0 with one line, the path and the time. Write both down. "Set the names" of the first procedure says
what to do at any other end and in a new shell. Where the host restarted inside this procedure, take step 1 on both
units and stop.

## 1. The root that serves, and the order

The root kept aside is the one that serves: "An unconfigured start still serves the root kept aside." (the entry). No
word moves an event from one root to another.

**Make no start with no configuration on `<new>`,** and no word and no start of an earlier build, ahead of the good ends
of the copy and its read back (point 2). Where you cannot hold that order, never make that start. No step of this page
needs it.

- *What the start does.* It ends at status 1 with the line of "The state", and it changed `spool/spool.db-shm` (played).
  Where a store's log still holds bytes it empties that log too (`validate`, `crates/tod-store-sqlite/src/lib.rs`; read
  in the code). A read back against a copy taken ahead of that start then ends at status 1. For a start that ran between
  the copy and the read back, point 3 of the copy page says: stop, and keep the copy.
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

**Where the line of "The state" brought you here,** take step 1 on the unit that made the start. Where the new unit made
it, its names or its cap are not as the record has them. No landed line sets a unit's names, so hand the line over, and
go on only once they are set again. Where the deployment is to serve on from the configured root, this page ends there.
At the same line again, stop. A start that was refused ahead of any copy does not bar the copy of point 2 (not played).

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
   point 1 stops the new unit by step 1. Behind status 0 of its closing word go on with point 3 of this page, in the
   place of the start that the copy page names there. Where its lines lead to step 6 of the first procedure, stop ahead
   of it: a laid copy lacks the tasks done since it was taken, so the compare would send their bodies a second time.

No measured row bounds the wait of act 3: set a longest wait ahead of act 2. Where nothing reads the document, wait that
long and go on with act 4, since point 3 is the typed read. A stop that comes too early can cost a further session of
each undone bundle. Where the document does not reach 0 and 0 in that time, take step 1 on the new unit, and then stop.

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
   (`Stepper::step`, `crates/tod/src/serve/run.rs`).
3. Step 1 on the new unit.
4. `env -u TOD_FRONT_FOR tod status "$data"`. Good end: status 0, and the line `source=triage` holds `state=paused` and
   `pending=<n>`. More than 60 s behind the source's last check it holds `state=stale` there, which is a good end too:
   `<n>` is the same (`SourceState::of`, `crates/tod-kernel/src/operator/status.rs`; read in the code, not played).

`<n>` counted every undone bundle, 49 of 49, with no provider call (played). The line holds no id.

- **`pending=0`:** the root is drained. Go on with point 4. The root stays paused until `tod resume`.
- **`pending` above 0:** run `env -u TOD_FRONT_FOR tod resume "$data"`. Good end: status 0 with `paused=no`. Then set a
  new `at`, write it down, and take point 2 again from its act 2, with the senders still stopped. Take this branch once:
  at a second count above 0 leave the root paused, and stop. This order was not played.
- **Any other end** of a word: read its line by "The line of a refusal" of step 5. Behind the end of a holder run the
  same word again. At every other line stop.

## 4. The compare, and the stop

**Stop here, send nothing again and take no first configured start.** What is owed is a compare of each sender's
acknowledged ids with the keys of the configured root. No landed line prints a key or reads a sender's record, so this
page gives no command for it: hand it to whoever owns the deployment. The new unit stands stopped with its root paused,
and the standing unit stands stopped. This page starts neither of them before the compare is made.

What the play compared, by its own read of both roots:

- *To be sent:* the body of each acknowledged id that holds no done task on the configured root. The bodies held under
  `intake` are among them.
- *Not to be sent:* each body whose id holds a done task there, also where its sender never read the answer.

Set two kinds apart first, since no row tells of them: a body whose sender read no answer and whose id holds no done
task there, and a body whose task was cancelled there. Hand their ids over with the compare, and send neither before the
deployment's owner decides.

The word's line `source=intake` holds the count of the bodies held under `intake`, `pending=5` for five of them
(played). No word prints their ids. The compare does not tell a bundle that no session touched from one whose session
was charged, so points 2 and 3 stand ahead of it.

Behind the compare, and not before:

1. Read in the deployment's record what keeps the new unit off, as point 5 says.
2. "Set the names" for `<root>`: the command above with `<root>` in the place of `<new>`. Write both values down. From
   here `data` names the root that serves, so say no `tod pause` with it.
3. Step 7 on the standing unit, until it has started healthy.
4. Send to the standing unit the bodies that the compare names, with those set apart that the deployment's owner decided
   to send, and no other. No landed line sends a body: the deployment's record names each sender. Good end: the answer
   202 for each body. A body answered 400 is refused for good: hand its id over. At any other outcome the sender sends
   that body again under the same `id`, and the root drops a repeat
   (`docs/decisions/219-the-four-endpoints-what-each-answer-promises-and-the-sender.md`).
5. A sender sends each event again by itself until it has read 202 or 400 (the same file). So let a sender run again only
   where the deployment's record shows that it holds back the bodies that are not to be sent and those not yet decided.

Played, eight rows with a full drain. Without the compare 5 of 5 bodies held under `intake` had a task on neither root
(four rows), and 3 of 3 bundles whose answer the sender had not read were handled twice (two rows). With it both counts
were 0, and neither root's word marked a second task. 60 of 60 held bodies sent to the standing unit were done at the
first read (two rows).

## 5. The end

The configured root stays paused by the first word of point 3, and its unit stays stopped, at a boot too. No landed line
gives what keeps a unit off: read it in the deployment's record, as "Which root serves" of the copy page has it, and
stop where the record does not say. `tod resume` lifts the pause, so do not say it on this root.

Played: with the root not paused, one start by hand ran 3 of 3 bundles that had gone to the standing root and charged
each, in two plays. With the root paused, the unit read `healthy` with `triage` in the state `paused` and ran none in
about 54 s, in two plays.

## Cleanup

Point 2 leaves a copy beside the configured root's data directory. "Cleanup" of the copy page says how it is kept and
removed. Its command builds the path from `data`, so set the names for `<new>` again first. This page gives no removal
of the configured root.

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
kept root; a pause said through the running service; a root that holds a project's source; a session's unit; a real
provider, agent or sender; the default build's binary as the standing service; the system's manager; a read of the
holders with root's rights; a boot.
