# Two named limits of the owner-only modes
Area: Local blob store

The published sentence is C7 of the package 1 specification: "A store directory has mode 0700 and each file in
it 0600, whatever the process's umask." The lead rules two named limits on it, for the blob store and the
record store alike (the second delta round's C28 and C29). First, the umask: the bundled engine creates a log
and its index under the process's umask and sets their modes afterwards, so the sentence holds under a umask
that keeps the owner's read and write bits. This is a limit of the bundled engine, enforced before the engine
is given the file: the open's checks read the modes of the file and its engine files first, so a log or index
that a process killed in the masked moment left without its owner's write bit is `Unsupported` until its mode
is repaired, and the engine never opens it; one that kept the write bit and lost the read bit passes those
checks, and the engine's open of it fails. Second, a default access list: on Linux a
default access list on a directory sets a new file's initial mode in place of the umask, a root that `create`
makes inherits its parent's, and setting the root's mode leaves it in place. The crate reads mode bits alone,
so a default access list on the root is outside what the crate checks, and the caller gives a root without
one. For the blob store, "The engine files stand at 0600 whatever the umask" replaces both limits; they stand
for the record store.
