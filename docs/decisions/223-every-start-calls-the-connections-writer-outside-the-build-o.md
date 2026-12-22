# Every start calls the connections writer, outside the build of data
Area: Service

Every start of the service calls `tod::connections::store_admitted` once, with the two admitted connections `INTAKE`
and `TRACKER` as their constants stand, under the scope of the source `intake`. The call stands in `serve::wire`,
behind the check of the registration and ahead of the client's home, the three reads of referenced values, the bind
and the first `healthy`. This answers question Q14 of issue #189's specification, on where the host calls the writer
and under which scope.

The call stands outside the build of `data`. The build runs once, at a first start, and a kill between its rename and
the call leaves a root with no connection record. The next start's call completes that root. A start over a root that
holds both records reads two keys and commits nothing. The scope is that of the compartment which the check of
the registration answers, so no start reads the registration again for it.

An error of the writer ends the start `unhealthy` with the reason `connections` at status 1. The line is

    tod serve: connections: <the data directory>: <the writer's error>: <the port's error>

and it stands beside the table of `367-a-refused-start-and-a-loop-s-fault-print-one-line-that-names.md`. After an
error of the blob store's put, `192-a-writer-stores-the-two-connections-and-their-manifests.md` binds the caller to one
of three arms. The service ends and drops every handle. The arm itself, such as the copy of a root behind a failed
sync, is the act of the operator who reads the line, and a unit that restarts the service starts again before that
act.

## No start compares a stored connection with the listed value

The writer decides by the presence of a key, and this ticket adds no comparison. No release has changed a constant of
`INTAKE` or `TRACKER`, so every record that the writer stored holds the listed text, and the first deployment's head makes
its stores empty. The first change that edits a constant of `INTAKE` or `TRACKER`, or the stored form of a connection's
manifest, brings the comparison and its error in the same pull request. That change also says how the row of a standing store
moves, since the writer stores absent keys alone. Until then a stored connection that differs by damage, or that a later
release wrote, is not told.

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
  change that edits a constant of `INTAKE` or `TRACKER`, or the stored form of a connection's manifest.
- `216-the-service-s-entry-is-library-code-of-the-package-tod.md`: "the start reads the registration on every start and
  writes nothing". The check of the registration writes nothing. The start then stores each absent connection.
- `218-a-start-reads-its-three-references-between-the-open-of-data.md`: "The order of a start: `starting`; the set-up and
  the open of `data`; the client's home". The writer's call stands between the open of `data` and the client's home.
- `205-the-ids-the-run-and-the-payload-of-an-entry-a-verb-writes.md`: "the first deployment's ticket owes it beside its
  call of the connections writer of #189". The set-up's registration already puts the blob of no bytes in the
  compartment of the scope of `intake`, which is the compartment of both connections, so the call adds no put of it.
- `370-tod-status-judges-a-service-s-data-directory-as-a-start-does.md`: "judges the root as the next start judges it",
  and "The word leaves out three steps that a start takes beside the judgment". A start takes a fourth, the writer's call.
  `tod status` does not call the writer, so it can read a root whose next start ends with `connections`.
- `192-a-writer-stores-the-two-connections-and-their-manifests.md`: "No case drives a commit that answers `Conflict` or a
  commit that applies and answers `Unavailable`". The second case above drives the conflict. The rest of the sentence
  stands.
