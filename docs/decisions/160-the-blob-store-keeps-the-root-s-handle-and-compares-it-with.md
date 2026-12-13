# The blob store keeps the root's handle and compares it with the root's path
Area: Local blob store

A store keeps one handle on its root, or the fault of its failed open. `create` opens the root's parent before it
makes the root, where the parent's path, links followed, names a directory, and opens the root once its mode is
set and before it writes the marker; it syncs each of the two handles where it synced the directory by its path
before, and keeps the root's. A handle that cannot be opened is answered at its sync's step with the open's class
and code. `open` opens the root's handle behind its checks of the root's kind and mode and before it reads the
marker, and keeps it. Where that open fails, `open` still returns the store, with `fault()` unset; the first put
that needs the root's sync answers the open's fault at the step "sync the root", and the handle stays quarantined
until the store is opened again, also after the root's mode is restored. A compartment's first put on a handle
syncs the kept handle under the store's lock, and a later put into that compartment runs no root sync. No handle
is duplicated.

Behind the root's sync and ahead of the log's sync of the full mode, the first put compares the kept handle's
device and inode with the metadata at the root's path, no link followed. A difference answers `Unavailable` at
"sync the root" with class other and code 0 and quarantines the handle. The building and the log's sync work by
the root's path, and the kept handle covers their names only while it is the directory at that path. A root moved
away or replaced after `open` breaks the crate's namespace rule. Where the path is absent, the answers are the
earlier ones in both modes: for a compartment that a `get` opened, `Unavailable` at "sync the root" with the
system's error and a quarantined handle, and for one not yet open, a failed building before any sync. Where
another directory stands at the path, a put into a compartment not yet open that reaches the comparison has built
that compartment's file there and is then refused; a building that fails there fails ahead of the comparison. A
compartment the handle has already synced runs no root sync and no comparison.

The duty, which the crate's rustdoc states under "Order for callers": after a failed sync of the root or of its
parent, the caller counts the failed `create` or `put` as having stored nothing and puts nothing more under that
root as it stands, through any handle. After a failed `create` it removes what the call left only where that call
made it and the caller has had exclusive access since, and creates the store again. After a failed `put` it
copies the store, after every handle on it is dropped, into a new directory in the order of the restore
paragraph, before it commits a record that names a payload put after the failure. A later sync of that directory
that passes shows only that no further error was recorded. A new `open` of the same root returns a handle with no
memory of the failure, so the duty binds the caller. A `create` again at a root that a failed `create` left
standing is no evidence for the root's entry, so where the caller cannot remove that root it creates the store at
another path.

The answers that change, as the blob store's row of the specification's list of what is newly refused or
narrowed has them: the store refuses no file. A handle that `open` returned on a root it could not open for
reading stays quarantined from its first put, where the earlier code put once the mode was restored. Where the
entry at the root's path is no longer the directory the handle holds (another directory, a link to the moved one,
a file), a compartment's first put that reaches the comparison answers `Unavailable` at "sync the root" and
quarantines the handle, in both modes; there the earlier code stored the blob, or under the full mode with no log
at the path answered `Unavailable` at the log's step. Widened: a first put passes after the root lost its read
bit, on a handle that opened the root before. `get` is untouched, and a refused put stored no blob.

A directory handle's sync reports each writeback error of the directory recorded since the handle's open, once.
It can also report one recorded before its open that no descriptor had been told of. It never reports one that
another descriptor was told of before this handle opened. The engine's own directory sync is such a descriptor.
The ground is the kernel's error sequence counter (https://www.kernel.org/doc/html/latest/core-api/errseq.html).
The claims rest on a local journaling file system that honors file and directory syncs. The entries above the
root's parent are the caller's to make durable. The unit cases pass recording or failing functions to the
private bodies, or a socket as the kept handle: they check the order of the calls and the answers, and are no
evidence of a power loss.
