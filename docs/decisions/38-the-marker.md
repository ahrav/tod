# The marker
Area: Local blob store

`create(root, durability)` accepts an absent path or an empty directory. It makes the root with mode 0700, or
sets that mode on the empty directory it was given, syncs the root's parent, creates the marker new under the
private name `.new-LAYOUT` with mode 0600, writes it whole and syncs it, publishes the marker by a hard link to
`LAYOUT`, removes the private name and syncs the root. The review panel's second round moved the parent sync
ahead of the private marker, so a create that fails there leaves an empty root that a retry uses. This replaces the order "creates the marker `LAYOUT`,
syncs it, then syncs the root and, where it made the root, the root's parent", for two reasons the review panel's
first round found. In that order `open` accepted a root whose create failed at a later sync, and of two creates
that overlap on one path the one that won the marker could be the one that did not make the directory and so
skipped the parent sync. Now a root that holds `LAYOUT` has the marker's bytes and the root's own entry behind
completed syncs, whichever caller made the directory; the entry `LAYOUT` itself rests on the root sync of
`create` and, for an opener that reads it first, on the root sync before each handle's first put into a
compartment. The parent is synced on every call, so `create` on an empty directory under a parent the caller
cannot open fails at "sync the root's parent". A create killed or failed between the private marker and the
link leaves the private name: `open` refuses that root with `NoMarker` and `create` with `PathExists`, and the
root is cleared by hand once no creator uses it; after the link, `open` accepts the root. A create that loses
the race for the marker, at the private name or at the link, returns `PathExists` and removes the private name
it made, if any; every other failed call leaves what it wrote. The marker is four
lines, each ended by a newline: `tod-blob-fs`, `layout 1`, `hash blake3` and `durability full` or
`durability nosync`. `open(root)` never creates: it refuses, with one `OpenError` variant each and in this
order, a root that is absent or no directory (`NotDirectory`), a group or other mode bit on the root
(`ModeBits`), no marker (`NoMarker`), a group or other mode bit on the marker (`ModeBits`), and then, after it
checks that the descriptor it opened names the entry it checked (`Marker` otherwise), reading at
most 64 bytes of the marker, a marker it cannot parse, a cut one included (`Marker`), a layout other than 1
(`MarkerLayout`, read from the second line before the rest, so a later layout is named as such), and a hash
other than `blake3` (`HashName`). `open` reads the marker alone, so its work does not grow with history, and a
compartment's file is checked when a call first names the compartment. Both calls strip a trailing slash from
the root's path before any check, so a symbolic link at the root is refused with or without one. `create` refuses a path that holds
anything other than an empty directory with `PathExists`. Each variant's `Display` is its name and fields, so a
reason reads the same in every text that carries it, and a failed filesystem or engine step is `Failed` with
its step, class and code.
