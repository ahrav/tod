# A body's whole hash resumes at the parts it shares
Area: Kernel verbs

The manifest of a provider body holds the hash of the whole body beside the hashes of its parts. A relayed call took that
hash over every byte of a body whose leading bytes are, as a rule, the run's last body. Once a body's parts passed their
read-back, `KeptRun::hashed_parts` holds a count and the state of a hasher that has read exactly that many leading parts
of the body. The count is all parts but the last, or every part where the body ends at the count that its own call
resumed from. A call resumes from the state where its leading parts equal those of `KeptRun::body` byte for byte through
the whole count, and it reads every part behind the count. Any other call starts from the first byte.

- **The hash is the same.** The leading parts are compared by their bytes and lengths, and a hasher that has read the same
  bytes answers the same hash. Part hashes decide one other thing: which parts behind the first change stay out of the
  batch, as `242-a-body-s-new-parts-are-put-as-one-batch.md` says. A case rebuilds each stored body of a run whose bodies
  grow, shrink and change at their first and at a later part, and the rebuild proves the whole hash. Builds with debug
  assertions also compare each resumed hash with a hash of the whole body.
- **Why the last part is left out as a rule.** A body that ends in closing brackets behind its newest message changes in
  its last part at every call, so a state behind that part would serve no later call.
- **When the state serves no call.** A body that first differs from the kept one ahead of the count is hashed whole. That
  is a body whose changing tail is longer than one part, or whose short tail crosses the boundary of a part. Its part
  hashes are reused up to the first part that differs, and each part behind that one is hashed again, equal or not. Such
  a call costs what it cost before. How often real bodies have this shape is not measured.
- **What is kept.** One hasher for the worker's run, about 2 KB, in memory. It is replaced where the part hashes are.
- **The public verb** starts with nothing kept, reads the whole body and keeps no state.
