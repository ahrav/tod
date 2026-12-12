# Building a compartment's file: its sync points and the hard link
Area: Local blob store

A compartment's file opens at the first `put` or `get` that names it, and a `get` on a compartment with no file
returns none and creates nothing. The first `put` into a compartment with no file builds the file, in this
order:

1. It creates a new private name `.new-<pid>-<counter>.db` in the root with mode 0600, the counter counting
   from 0 in each process. A private name that exists is never opened or reused: the builder takes the next
   counter, so a leftover of a killed building stays as it was. A name whose log, index or journal name holds
   any entry counts as taken too: the builder removes the name it just made and takes the next counter, since
   the engine would delete or truncate those files beside an empty database.
2. Through the engine, opened without its create flag, it sets the page size to 1,024 and then the
   write-ahead log (the reverse order gives 4,096-byte pages), stepping that statement to its end so an
   error from writing the database header the switch commits reaches the building, then runs one transaction that sets the
   application id, makes both tables, inserts the `meta` row with the compartment's 16 bytes and sets
   `user_version` 1. It runs a full checkpoint and requires it to copy every frame, so a failed sync inside
   the checkpoint reaches the building with its extended code, and closes the connection.
3. It checks that no log file remains beside the private name, so the private file holds the whole layout;
   only an absent entry passes, and any other result of the lookup fails the building.
4. It syncs the private file.
5. It publishes the file by a hard link to its final name. A link never replaces a name: where the final
   name exists, another builder won, and this one opens the winner's file.
6. It removes the private name.
7. It opens the final name with the checks of `adopt`.
8. It syncs the root before this handle's first put into the compartment returns. The loser of a race, and
   a handle that finds the file already there for its first put, sync the root the same way.

The root sync follows the open of step 7 because that open creates the compartment's log file, whose directory
entry the engine syncs with its result unchecked; the adapter's own sync of the root is checked. A builder
killed between steps 5 and 6 leaves a private name that is a second hard link to the published file. The
engine derives the log and shared-memory names from the path it opens, so a private name is never opened with
the engine, and a later sweep of leftovers only unlinks them. The building writes no payload; the first put
then runs as any other. A final name therefore names a complete
file, and of two processes that build one compartment at once each writes into the one file the link
published. A rename would replace a name: the second builder's rename would unlink the file the first builder
already writes into, and the first builder's rows would be lost, which the acceptance case of two processes
shows. A filesystem or engine error while building that is no failed sync returns `Unavailable`, removes the
private file where it can and leaves the handle usable. A failed building also removes the log, the index and
the journal beside its private name where it can: under a file size limit the engine left the log and the
index when the layout's write failed, and each further attempt left two more entries in the root, which
nothing sweeps in this increment. The names are the builder's own, since it made the private name new and
found no engine file beside it. A failed sync of the file or of the root, and a sync
failure the engine reports while it writes the private file (its extended codes for a failed file or directory
sync), return `Unavailable` and quarantine the handle.
