# The tests remove what they made, by name
Area: Local blob store

By the lead's ruling, this rule replaces the ticket's words "removed before use and after success" for the
scratch directories of every test of `crates/tod-blob-fs` that makes one. A case's directory is new: its name
holds the case, the seed where the case draws from one, the process id, a count and the time, and `mkdir`
makes it and fails where the name exists, so nothing is removed before use. A child process gets the
directory's path from its parent. After success the case unlinks the files it recorded (the store's files and
their engine files, markers, its own fixtures) and removes each directory it recorded with `rmdir`, deepest
first and its own last. The teardown walks no tree, follows no link at a recorded name's last component, changes
no mode and calls no recursive removal: an unlink removes a name and never a link's target, and `rmdir` fails
on a mount point and on a directory that holds an entry the case did not record. An unlink through a replaced or
mounted parent removes the name that the parent then holds, so the case keeps each directory it recorded in
place until the teardown, and before its first unlink the teardown checks that the case's directory, each
recorded directory and each parent of a recorded name is a directory and no link, and that the case's directory
and each recorded directory keep the device and inode they had when the case recorded them after they existed;
a bind mount over such a directory changes its inode. A store root is recorded before `create` makes it and once
more after, through the test files' `create` helpers, so its device and inode are known from then on; a case
that itself puts a new directory at a recorded name records it again (the second delta round's C1). A
recorded directory that stands at its name with no device and inode recorded after it existed is refused, and
one absent at its name passes, as a reserved root that a case never made (the third delta round's C2 and C3);
an existing parent of a recorded name below the case's directory that the case never recorded is refused in
the same way, one absent at its name passes, and a lookup error other than an absent entry fails the case with
the path (the fourth delta round's C27 and C26). The check fails the case with the path and removes nothing; a
replacement made between the check and an unlink stays outside it. Setup makes each directory with mode 0700
and changes no mode by path afterwards: it reads the new entry without following a link and fails the case
where the umask took an owner bit. A teardown that cannot finish fails the case with the
path it could not remove and leaves it; a failed case leaves its directory for the developer to read, and the
build's own clean removes the scratch root. The rule takes the place of a cleanup that would detect mounts and
links, since such a guard is judged by every form it misses, and it answers the review panel's C80 (round 1)
and C83 and C84 (round 2); the check of the recorded directories answers C3 and C69 of the delta round and
narrows that sentence to the case's own directories. One helper, `tests/support/scratch.rs`, holds it for the unit tests and for every
test binary, and its own tests show a link's target, a linked ancestor's other entries, and the contents of a
bind mount, a link or another directory put at a recorded directory's name left whole, a store root reserved
before `create` included.
