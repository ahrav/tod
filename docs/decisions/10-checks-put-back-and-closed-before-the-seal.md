# Checks put back and closed before the seal
Area: Invariant tests

A reader that built none of the second part of the invariant file read its commits one by one for weakened
assertions, before the file is sealed. It found one check lost between two commits and three checks that take less
than their cases state. Four points close them. The fourth sharpens the second rule of "Two rules added before the
seal": an intake call is now judged against the fixture's own pushes, not against the kernel's stored cursor.

- **The delegated case keeps its acting task.** After the denied reads of
  `delegated_task_resolves_current_grants` the stored leaf task still names its own scope and the task that
  delegated it, `(own.id, Some(chain.levels[depth - 1].task))`, beside the equality of the actor's scope record
  and its store version. A read gate that denies correctly and clears the acting task's `parent_task` fails.
- **The publish case's label and its denied baseline.** Directly after the label's `request_effect` every
  destination is quiet; directly after its dispatch the destination holds exactly the label's one send and its one
  write of the label's bytes, and every other destination is quiet. The denied dispatch of the actor's comment is
  compared with the operation row the case read at the request, `Intended` with no receipt at that store version,
  so a read between the request and the dispatch cannot move the baseline.
- **Every intake call is judged against the fixture's pushes.** `intake_once` takes the positions the fixture's
  pushes of the source returned. The call consumes the next of them, one for each event it stores and each
  duplicate it counts, and directly after it the returned position, the stored cursor and the acknowledgement
  each stand at the position of the last consumed push, or at the stored position before the call where it
  consumes none; `stored_new_events` judges the added events through that position. The stored position before
  the call must end a prefix of the pushes. `intake_refused` also holds the stored position across a refused
  call. The fixture keeps the positions its pushes returned, and the second source passes the one position its
  push returned. A kernel that returns, stores and acknowledges one agreed position past the last push fails.
- **The burst's last scan.** After the drain of `burst_with_service_stopped` the scan holds exactly the original
  bundles, by delivery key and by event id, each `Handled` under the task that bound it. A late step that
  overwrites a handled event's delivery key fails.

The four read-backs of a stored authority that earlier commits removed, the two empty-fixture checks of the burst
and the replay of each wait cut on a fresh store stay as they are: each read-back was a commit of the fixture
whose behavior the cases assert, and the reader judged the other two sound.
