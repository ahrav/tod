# Every start calls the connections writer, outside the build of data
Area: Service

Every start of the service calls `tod::connections::store_admitted` once, with the two admitted connections `INTAKE`
and `TRACKER` as their constants stand, under the scope of the source `intake`. The call stands in `serve::wire`,
behind the check of the registration and ahead of the client's home, the three reads of referenced values, the bind
and the first `healthy`. This answers question Q14 of issue #189's specification, on where the host calls the writer
and under which scope.

The call stands outside the build of `data`. The build runs once, at a first start, and a kill between its rename and
the call leaves a root with no connection record. The next start's call completes that root. The issue's list of files names
`crates/tod/src/serve/run.rs` for the call. It stands in `crates/tod/src/serve/wire.rs`, where the start opens its stores. A start
over a root that holds both records reads two keys and commits nothing. The scope is that of the compartment which the check of
the registration answers, so no start reads the registration again for it.

An error of the writer ends the start `unhealthy` with the reason `connections` at status 1. The line is

    tod serve: connections: <the data directory>: <the writer's error>: <the port's error>

and it stands beside the table of `367-a-refused-start-and-a-loop-s-fault-print-one-line-that-names.md`. After an
error of the blob store's put, `192-a-writer-stores-the-two-connections-and-their-manifests.md` binds the caller to one
of three arms, and to a read of `FsBlobStore::fault` ahead of the drop of the handle. The start drops its handles without
that read. Its line holds the fault's text for a person. The arm itself, such as the copy of a root behind a failed sync,
is the act of the operator who reads the line. A unit that restarts the service starts again before that act: the new
handle holds no fault, so the start puts the manifest and commits its record again on the same root. The loop's own exit on a blob fault leaves the same restart. No mark in the
root holds the next start back. Such a hold would cover both exits and is no part of this ticket.

The case `a_failed_put_ends_the_start_and_the_next_start_on_the_same_root_stores_both_connections` of
`crates/tod/tests/serve_failed_write.rs` pins this conduct as it stands: a restart on the same root repeats the put and
the commit. The decision panel ruled on the conduct on 22 December 2026, as the next section holds it, and a later ticket
that changes it moves this case by name. The case sets a file size limit and rewrites the compartment's file at
65,536-byte pages. At the store's 512-byte pages the puts of both manifests fit under the least limit that leaves room
for an index file.

## The conduct behind a blob fault, as the decision panel ruled it

**The stated conduct.** Behind a fault of the blob store, at the start's exit and at the loop's, the service ends at
status 1 with the fault named in its line and in the health file. The line holds the fault's text. The health file holds
the reason's word, `connections` behind the writer's put and `stores` at the loop's exit. A restart on the same root with
no copy is the service's stated conduct. This narrows, for the service alone, the duty that
`192-a-writer-stores-the-two-connections-and-their-manifests.md` states under "After a blob error on disk" and that
`crates/tod-blob-fs/src/lib.rs` states for its callers. The narrowed sentences of decision 192 are, for the root and for a
compartment:

- "A fault at the step "sync the root" binds the caller to the duty that `crates/tod-blob-fs/src/lib.rs` states under
  "Order for callers": it puts nothing more under that root as it stands, through any handle, drops every handle and
  copies the store into a new directory in the order of that file's restore paragraph before it commits a record that
  names a payload put after the failure."
- "The on-disk pair then stops meeting the pairing condition above for that compartment: before a call commits a record
  that names a payload of that compartment, the caller drops every handle and copies the store into a new directory in the
  order of the restore paragraph."

Both files keep their bytes. One sentence was to stand in the blob store's doc behind "A new `open` of the same root returns
a handle with no memory of the failure, so the duty binds the caller.", and to name this file as the place where the duty
is narrowed for the service. The builders' comment check refused three wordings of it, so the pointer stands here alone,
and the sentence is a row of the documents list.

**Its ground.**

- The service's start refuses every store directory that is not on XFS. `on_xfs`, at line 225 of
  `crates/tod/src/serve/setup.rs`, refuses a directory whose file system type reads as anything but `xfs`. `judge_with`
  calls it for the data directory, `records`, `blobs` and `spool`, and every start reaches `judge_with` through `open`.
  A first start also calls it at line 146 for `var/tod`, ahead of the build of `data`.
- Each start's first use of a compartment writes its log again, syncs it, copies every frame into the main file and syncs
  that file, so what a refused sync left in doubt is written and synced again by the restart. The step is `first_use` of
  `crates/tod-blob-fs/src/write.rs`. It writes and copies where the log holds bytes, and syncs an empty log alone.
- An outside measurement of 22 December 2026 read the restart 5 s on with no copy equal to the control with the copy in 84
  rows. In 48 of them the refused sync was that of the blob store's root, inside the start's manifest put and inside a
  step's put of a payload. In 36 it was that of a compartment's main file and of its log. On each image every manifest and
  payload read by its key, every answered arrival's event stood with a whole payload, and a start on the image came up.
- An outside measurement of 25 December 2026 ran the deployed artifact of `b365e9ec99a6`, unchanged, under its unit on a
  scratch host and one tagged test volume, one run a row. In 24 runs a write-back really failed and the service restarted with
  no copy: 7 at the sync of the blob store's root with 4,830 accepted events, 8 at the compartment's main file with 6,966 and
  9 at its log with 8,024. Of the 19,820 accepted events 0 were lost and 0 were handled twice, and 0 referenced bytes were
  absent or damaged. Against the control with the copy, 9 runs with 18,967 keys, 0 were different.

**Its limits.**

- The 84 rows are a library's model on one host, with a restart by a script and no unit. In the model a refused sync drops
  a file's dirty marks, and a directory's names become durable with any passed sync. The 24 device rows ran under the unit.
  They do not show a real power cut of the host, a disk that loses confirmed writes, a torn sector or the second region.
- On a disk that reports a lost write as done, an accepted event of 512 bytes that was answered 202 was absent behind a kill
  inside the sync of a log and a start, in 3 of 3 runs, while the service read healthy. With five events of 1 MB, each start
  was refused until the volume was mounted anew in 11 of 12 runs. In 6 of those 12 runs events handled ahead of the fault were
  damaged, and one such run opened healthy at its first start. The cause as measured: at a start the service drops the
  cached pages of each log and keeps those of its main file, so on such a disk it pairs a main file of the cache with a log of
  the volume. With the main files' cached pages dropped too, 0 of 3 runs were refused and 0 of 3 had earlier events damaged,
  with the events of the fault absent in each. The loss of the events of the fault rests on the sync's answer. The refusals
  and the damage of earlier events are the start's own pairing, which a later ticket changes.
- In a harsher model, where a refused sync of a directory loses the names that waited on it while later syncs pass, one
  cell loses: behind a clean stop, with the root's sync refused at the first put of the next start and the process ended
  inside that call, the restart answers arrivals whose payloads a power loss then takes, with the service healthy. That
  was read in 4 rows. The 4 rows with the copy lose nothing.
- On XFS under a kernel an outside row reads that a refused sync which commits names shuts the file system down, so that
  cell ends loud there.
- Neither a mark in the root nor a sync and a read of the names at the start tells that cell.

**Observations beside the 24 device rows.**

- On the healed device the first start behind a log fault was refused once, since the spool's log could not be emptied (engine
  code 1034). Behind 20 s of refused writes that happened twice in a row. Each next start opened.
- Behind a fault at the sync of the root the file system shut down, and no start succeeded until it was mounted anew.
- The health read stayed healthy while the oldest pending event was 205 s old against the bound of 120 s, so a deployment's
  alarm reads the age.

**What it owes.** A device row ahead of the first deployment's act, in this ticket's chaos stage: on the deployment's own
XFS volume, kernel and mount options, under the unit's restart with no copy, a real write-back failure at each of the three
syncs, a power loss behind the restart, and the image judged by key. A row that differs from the control with the copy
brings this entry back to the decision panel. The operator's copy stays the runbook's act. Its sign is the unit's journal
line with the blob fault's text.

**Who keeps the whole duty.** Every other caller of the blob store keeps it, and so does any change that lifts or widens
the check of the file system. The blob store's stated limit on ext4 stays outside this entry.

## No start compares a stored connection with the listed value

The writer decides by the presence of a key, and this ticket adds no comparison. The first deployment's head makes its
stores empty, so each record of them holds what this head's writer stores: the listed text, the scope that the start passes
with that scope's compartment, and the state `Admitted`. The comparison and its error come in one pull request with the
first change that edits one of these:

- a constant of `INTAKE` or `TRACKER`;
- the stored form of a connection's manifest;
- the scope that the start passes, the state that the writer sets, or any other field of the record that the writer would
  then store otherwise for the same registered scope. `created_at` is no such field.

That change also says how the row of a standing store moves, since the writer stores absent keys alone. It leaves a row whose
state a later act moved, such as a revoked connection, in that state. Until then a stored connection that differs by damage, or
that a later release wrote, is not told.

## The cases

In `crates/tod/tests/deploy_contract.rs`:

- `a_start_over_a_root_with_no_connection_stores_both_and_a_second_start_changes_neither`: the case calls the set-up
  alone, reads no connection record, and starts the entry. Both records read whole, `Admitted` under the compartment of
  the registered scope, with their manifests. A second start leaves each version and each field.
- `a_refused_commit_of_the_writer_ends_the_start_unhealthy_with_connections_at_status_1`: a child runs the entry over
  such a root. Its store clock, which the writer reads between its puts and its commit, commits the listed
  `intake` through a second handle, once, so the writer's commit meets a conflict. The health file is written twice,
  `starting` and `unhealthy` with `connections`. The status is 1, the line stands whole on standard error, no start line
  is printed and no reference is read. The next start stores `tracker` alone, and both records then read as listed.

The ticket names wrapped store handles for the second case. The start holds its stores by their concrete types from the
open to the loop's fault check, so a wrapped handle would reach a function of its own and leave the start's own path
unread. The case refuses the commit of the store that the start opened.

Four landed cases plant their damage by a narrower statement, since the compartment now holds two manifests beside the
blob of no bytes and an event's payload. Two landed counts of stored rows gain the two connection records.

## The texts this ends or narrows

Each quoted text keeps its bytes where it stands.

- `192-a-writer-stores-the-two-connections-and-their-manifests.md`: "Nothing calls the function yet. Where the host
  calls the writer, and under which scope, is question Q14 of the specification, decided with the first deployment's
  ticket." The start calls it, as above.
- The same file: "The comparison of a stored connection with the listed value, and the error it returns, come with the
  first host binary that calls the writer on a store it did not create." It comes with the first
  change of what the writer stores, as the section on the comparison lists it.
- The same file: "After an `Error::Blob` from the on-disk pair, the caller reads `FsBlobStore::fault` on the blob store's
  handle before it drops the handle." The start drops its handles without that read, and a unit's restart repeats the put
  and the commit ahead of any copy, as above. The section on the conduct behind a blob fault quotes the two sentences on
  the copy and narrows them for the service.
- `216-the-service-s-entry-is-library-code-of-the-package-tod.md`: "the start reads the registration on every start and
  writes nothing". The check of the registration writes nothing. The start then stores each absent connection.
- `218-a-start-reads-its-three-references-between-the-open-of-data.md`: "The order of a start: `starting`; the set-up and
  the open of `data`; the client's home". The writer's call stands between the open of `data` and the client's home.
- `205-the-ids-the-run-and-the-payload-of-an-entry-a-verb-writes.md`: "the first deployment's ticket owes it beside its
  call of the connections writer of #189". The set-up's registration already puts the blob of no bytes in the
  compartment of the scope of `intake`, which is the compartment of both connections, so the call adds no put of it.
- `370-tod-status-judges-a-service-s-data-directory-as-a-start-does.md`: "judges the root as the next start judges it",
  and "The word leaves out three steps that a start takes beside the judgment". A start also takes the writer's call as a step
  beside the judgment. `tod status` does not call the writer, so it can read a root whose next start ends with `connections`.
- `192-a-writer-stores-the-two-connections-and-their-manifests.md`: "No case drives a commit that answers `Conflict` or a
  commit that applies and answers `Unavailable`". The second case above drives the conflict. The rest of the sentence
  stands.
