# A body's whole hash resumes at the parts it shares
Area: Kernel verbs

The manifest of a provider body holds the hash of the whole body beside the hashes of its parts. A relayed call took that
hash over every byte of a body whose leading bytes are, as a rule, the run's last body. `Kept::hashed_parts` now holds
the hasher's state behind all but the last part of the last recorded body, and the count of the parts it read. A call
whose leading parts have the same hashes up to that count starts from the state and reads the parts behind it.

- **The hash is the same.** Equal part hashes stand for equal bytes, as they do for the blobs that the manifest names,
  and a hasher that has read the same bytes answers the same hash. A case rebuilds each stored body of a run whose bodies
  grow, shrink and change at their first and at a later part, and the rebuild proves the whole hash.
- **Why the last part is left out.** A body that ends in closing brackets behind its newest message changes in its last
  part at every call, so a state behind that part would serve no later call.
- **What is kept.** One hasher for the worker's run, about 2 KB, in memory. It is replaced where the part hashes are.
- **The public verb** starts with nothing kept and reads the whole body.
