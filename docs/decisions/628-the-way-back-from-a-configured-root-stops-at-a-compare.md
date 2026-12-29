# The way back from a configured root stops at a compare
Area: Service

Ticket 628. The runbook's page `docs/runbook/the-way-back-from-a-configured-root.md` brings a deployment from a
configured root back to the root that it kept aside. This entry decides the rules of that page that no entry holds. A
point is a point of the page. *Played* are the rows of an outside play of 28 December 2026 at `a61af22a016d`. *Measured*
is one outside measurement of that day on the builds of `113fb88ee126` and `c68eefe9b67e`. The page gives both with
their setting under "What was measured". A row is one run where it gives no count, and no figure is a bound.

## The rules

- **The copy and its read back are closed ahead of any start with no configuration on the configured directory (point
  1).** An operator who cannot hold that order never makes that start. Played: the start is refused and changes
  `spool/spool.db-shm`. A read back against a copy taken ahead of it then ends at status 1. The rule covers a word and a
  start of an earlier build too. Measured: the word of a build of `113fb88ee126` was refused on each of three configured
  roots that the service of `c68eefe9b67e` had made, and changed six files of the spool and the record store.
- **The configured unit is started once more, and its root drained, ahead of any resend (point 2).** Played, on roots
  stopped while one session hung: sent at once, the bundle whose session was charged had a task on both roots, 1 of 1 in
  each of two plays. Held and drained by the second start, 9 of 9 bundles were done there with 0 second tasks, in two
  plays, at the price of a second session of the bundle that hung.
- **Four landed words are the typed read of a stopped configured root (point 3):** the pause, the start, the stop and
  `tod status`. Played: on 15 of 216 stops, all of one timing, `tod status` alone read drained while a bundle stood
  undone. Behind the four words `pending` counted every undone bundle, 49 of 49. The good end is `paused=yes` with
  `state=paused`. Where they read above 0, the operator resumes the store and drains again, once, since each further
  start can pay for a further session. The resume waits for two reads of the deployment's record: the pause is the
  page's own, and what a session can read. That branch was not played.
- **The way back stops at the compare (point 4).** Behind it the bodies that the compare names go to the standing unit,
  and no other. Played: without it 5 of 5 bodies held under `intake` had a task on neither root, in four rows, and 3 of
  3 bundles whose answer the sender had not read were handled twice, in two rows. With it both counts were 0. No row
  tells of three kinds: a body for which its sender read neither 202 nor 400 and whose id holds no done task, a
  cancelled task, and the bodies of an id that two different bodies were posted under. Their ids go to whoever owns the
  deployment, who decides on them, for at most one body of an id. A body that a done task handled is of none of the
  three and is not sent, also where another body has its id. Where the compare cannot tell which body that was, neither
  is sent. A compare that cannot be made goes to the same owner, and the page sends nothing.
- **The configured root ends paused, with its unit stopped (point 5).** Played, in two plays each: with the root not
  paused one start by hand ran 3 of 3 bundles that had gone to the standing root and charged each, and with the root
  paused the unit ran none in about 54 s. The unit stays off at a boot too. What kept the standing unit off is lifted
  behind the compare alone, since a boot ahead of it would serve that root too early, and it is laid again where the
  start of that unit ends in a stop.

The page holds further rules, each with its reason. None rests on a played row:

- **The deployment's record answers ahead of the first stop ("The state").** Who makes the compare, what stops and holds
  back each sender, what keeps each unit off at a boot, who owns the root kept aside, what a session can read, which
  program each unit starts and which programs reach the configured root. The host's reads for the copy are taken then
  too. A record that is silent then stops the operator while the configured unit still serves. Two reads go on at a
  silent record. One is what puts the page's own copy out of a session's reach, which a root that drained does not need.
  The other is whether the root kept aside was left drained and with no pause, which the page reads itself ahead of the
  start of its unit.
- **Each start of the configured unit with no pause waits for the read of what a session can read (points 1 to 3,
  "Cleanup").** It covers the root kept aside and each copy, those of the way back too: a session can read them where the
  service's user can and no home hides them. The root kept aside is handed back to its unit's user only behind the second
  read of the stop, since a changed stop can lead to such a start.
- **A refused start goes to the deployment's owner, who decides which root serves (point 1).** No landed line sets a
  unit's names, and the refusal moves no delivery. Where the configured root serves on, the page ends at its healthy
  start and nothing is sent again. The same refusal again stops the operator.
- **The standing unit has no `TOD_PROJECTS` ("The state").** A start with that name and none of the nine is refused
  (`605-a-project-is-a-scope-and-a-source-cursor-below-the-triage-ro.md`).
- **A pause that someone else set ends the page (points 2 to 4).** The word prints it ahead of the page's own pause and,
  on the root kept aside, ahead of its start. Whoever set it decides on its end.
- **A host restart stops both units from the senders' stop to the standing unit's start.** Ahead of that the configured
  unit serves, or serves on, and its reads begin again. Behind it the restart stops the new unit alone, since the
  standing unit then serves. Where the health file of the new unit names another start, a compare is owed again: a paused
  service answers 202.
- **A start refused ahead of any copy leaves the copy allowed (point 1).** The copy then holds the root as that start
  left it, and the read back compares it with that same root.
- **The operator sets a longest wait for the drain and goes on with the copy at its end (point 2),** also where nothing
  reads the health document. No row bounds the wait, and the typed read of point 3 counts the stored events that are
  left.
- **The paused start must show `unread` 0 for `triage` (point 3).** If the operator cannot verify zero before the wait
  ends, the operator stops the unit and leaves the root paused. The stopped root's `pending` counts stored events alone;
  it cannot rule out an unread delivery. Both counts are required.
- **Only an absent `intake` key on the standing root permits a resend (point 4).** The standing root drops a repeated
  key even when the feed or body differs. The operator holds an identical body and records its task's outcome. A
  different body or an unreadable key remains unresolved and is not sent.
- **No copy is laid on the way back (point 2).** A laid copy lacks the tasks done since it was taken, so the compare
  would send their bodies a second time. This limits the way back alone.
- **The typed read is judged in one order (point 3):** a pause that was lifted, `state=stale`, any other state than
  `paused`, and only then the count. A lifted pause stops the operator at whatever state and count, since sessions can
  have run. `state=stale` stands in the place of `paused` (`SourceState::of`,
  `crates/tod-kernel/src/operator/status.rs`) and of a take-in that failed, since the age is judged first
  (`Kernel::intake_health`, `crates/tod-kernel/src/intake/mod.rs`). A sound root reads so too, more than 60 s behind its
  last check (`STALE_AFTER_MS`, the bound that the set-up stores for the source, `crates/tod/src/serve/setup.rs`), so the
  operator takes the start, the stop and the word once more. `state=unreadable` says that the last take-in failed, and
  the count can leave its deliveries out: a stop. Read in the code.
- **The stop and the root kept aside are read again behind the compare (point 4).** No time bounds the stop. A start of
  the new unit in it can take a body in that stands in no compare, and undone work of the root kept aside would run
  outside the compare. A stopped unit does not tell that it ran, so the read holds `started_at_ms` of both health files
  and `paused_at_ms` against the values written down. A changed stop voids the compare. The new one stands behind point 3
  where the pause held, and behind points 2 and 3 where it was lifted, so that it has values of its own to be read
  against.
- **A sender runs again only where the record shows that it holds back the bodies not to be sent and those not yet
  decided (point 4).** A sender sends an event again until it has read 202 or 400
  (`219-the-four-endpoints-what-each-answer-promises-and-the-sender.md`).

Two rules stand in fixed words:

- No landed line prints a key or reads a sender's record, so at the compare of the senders' ids an operator stops and sends nothing again.
- A root that the deployment leaves is kept aside with its unit stopped, and a delivery that it handled is not sent to the other root, since there it is a second task: the compare is what tells such a delivery, and nothing is sent ahead of it.

## The landed sentences that the page rests on

Both stand in `550-a-service-configured-for-the-agent-holds-two-sources-and-ano.md`, which keeps its bytes.

- "An unconfigured start still serves the root kept aside." The page takes this start for the standing unit, behind the
  compare.
- "The `spool` line of `tod status` is of `intake` alone. What stands unread under `triage` is read from `unread` in the
  health document of a running service. A stored cursor can cover a delivery before the spool acknowledges it, so
  `unread: 0` does not establish that replacement can proceed." The page waits on `pending` and `unread` of `triage` in
  that document and replaces no spool.

## Limits

- The drain is read on `triage` alone. At `1fd9b06ac0a4` the door and the worker send and receive bundles under
  `triage`, also on a root that holds projects (`605-a-project-is-a-scope-and-a-source-cursor-below-the-triage-ro.md`).
  A build whose door appends under a project's source needs that source in the drain too. No play held such a root.
- A session's unit hides the data directory and no copy beside it, and a session can read every other file that the
  service's user can read (`551-a-triage-session-is-handed-the-prompt-and-three-typed-values.md`). The homes that it
  hides are `/home`, `/root` and `/run/user`, by the resolved path (`HOMES`, `crates/tod-sandbox-unit/src/unit.rs`), so a
  copy beside the data directory is out of reach only where the service's user can read no file of it. The page asks the
  deployment's record for each and gives no command that moves a copy. No play ran a session's unit.
- The rows show what those plays read. They do not show that a way back loses or doubles no delivery.
