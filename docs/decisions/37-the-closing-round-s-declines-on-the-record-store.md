# The closing round's declines on the record store
Area: SQLite record store

By the lead's ruling of 2026-12-10 on the closing round of the record store's pull request, these findings stay
declined, each as a limit this entry states. The store's files are the adapter's alone, and the increment's fault
model is a killed process: a second writer that edits the catalog, the rows or the scratch tree during a case is
outside that model.

- C27, a cached trigger whose catalog row another writer removed: the commit guard compares the catalog rows on
  disk, and the connection runs the schema it parsed when the schema cookie last changed. A writer that removes a
  catalog row under `writable_schema` at the same cookie is a writer outside the adapter, so the guard covers the
  catalog as the adapter and the engine's own statements leave it.
- C15, a failed close reported as closed: a limit of the retired state. A handle whose `ROLLBACK` failed and whose
  close then failed is unusable: its reads, `now` and commits return `Unavailable`, and the native connection
  keeps its transaction and the write lock until the process ends, which frees the lock.
- C10, an impossible expected version on a damaged row: a put whose expected version is 0 or has no successor
  conflicts before it reads the row, as the port's top version does, so a damaged version cell on that key,
  which only a writer outside the adapter makes, answers `Conflict` there; the next read or guard that meets the
  cell quarantines the handle as damage.
- C36, a child that writes where its environment names: the parent sets the case directory on the child's own
  command, the directory is new and owner-only for each case, and no other process writes to it during a case.
- C18, a damaged-page fixture that may zero a file it did not inspect: the fixture's file stands in the case's new
  owner-only directory, where no other process replaces it between the engine's open and the descriptor's.

The findings at medium and below other than C5, C7 and C8 stay declined with these reasons. C5 (code 18 classed
two ways) closes with the length limit's removal, since the engine's code 18 now takes its class from the
primary code everywhere.

- C13: `fault()` names the first fault and a retired handle's read detail names the closed connection; an
  accessor for the retired state is an addition to the public interface.
- C26, C33, C19, C22, C14, C37, C32, C25, C28, C29, C20: each asks for a stronger test of a rule whose case
  stands; the probe of planted defects measured these cases, and its misses stand in the pull request.
- C17: the listings read files in the case's new owner-only directory, which no other process changes.
- C35: the case directories stand under the build's target directory; a umask that clears the owner's bits fails
  the first store of a case with a permission error, and no case passes wrongly.
- C12, C23, C21, C24: the text of a comment or a message, whose rule the code and its case state.
- C31: the length limit whose slack it names is gone. The probe still tests a pending event at the body bound
  with all four event index columns set.
- C30: a failure to build the scratch schema after the layout commits reports the layout step; the store is
  complete, and a retry of `create` returns `PathExists`, which the rustdoc's retry rule covers.
- C11: a malformed layout or form level in the commit's `meta` read quarantines the handle as every fault there
  does; only the class in the fault differs.
- C34: `now` calls the host clock before it takes the handle's lock, as its rustdoc states, on every call.
