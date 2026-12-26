# The worker keeps a run's last provider body
Area: Kernel verbs

This is a trade of memory for time. `Kept::body` holds a copy of the run's last recorded provider body in the worker's
memory. A relayed call compares its leading parts with that copy and takes the hashes of the equal ones from
`Kept::stored_parts`. It hashes the parts from the first that differs on. Before, it hashed every part of each body, and
a run's bodies share all but their last part or two.

- **The hashes are the same.** A part takes a kept hash only where its bytes equal the bytes that the kernel hashed.
- **What it costs.** The copy of one body for the worker's one run. A body that comes through a frame has at most
  1,048,577 bytes. The buffer grows as a vector does, so it can reserve up to twice the longest body of the run. It is
  freed when the run ends.
- **What was measured beside it.** A buffer of exactly one body's length took 0.6 percent more host time on the session
  that the change was measured on, which is inside the noise, and freed at most one body more. The plain form stays.
- **What follows from the shared parts.** `242-a-body-s-whole-hash-resumes-at-the-parts-it-shares.md` counts them by this
  comparison now. A part behind the first change is matched by its hash, as
  `242-a-body-s-new-parts-are-put-as-one-batch.md` says, and is not put again.
- **The public verb** starts with nothing kept and hashes every part.
