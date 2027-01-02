# The worker keeps a run's last provider body
Area: Kernel verbs

This is a trade of memory for time. `KeptRun::body` holds, in the worker's memory, a copy of the run's last provider body
whose parts passed their read-back. The commit of that body's `request` entry can still have failed. A relayed call
compares its leading parts with that copy and takes the hashes of the equal ones from `KeptRun::stored_parts`. It hashes
the parts from the first that differs on. Before, it hashed every part of each body. The form rests on a run whose bodies
share all but their last part or two, as those of the measured sessions do. How the bodies of a real program differ from
one call to the next is not measured.

This adds four items to the list of what a worker keeps across passes in
`82-the-worker-keeps-the-submitted-run-and-each-source-s-scan.md`: the run's next request position, this body, its part
hashes and one hasher. `Rule` holds them for one run and goes with it.

- **The hashes are the same.** A part takes a kept hash only where its bytes equal the bytes that the kernel hashed.
- **What it costs.** The copy of one body for the worker's one run. A body that comes through a frame has at most
  1,048,577 bytes. The buffer grows as a vector does, so it can reserve up to twice the longest body of the run. It is
  freed when the run ends.
- **What was measured beside it.** A buffer of exactly one body's length took 0.6 percent more host time on the session
  that the change was measured on, which is inside the noise, and freed at most one body more. The plain form stays. That
  reading is of the first form of this change, which copied the whole body at each call. It was not repeated since the
  copy leaves the shared leading bytes in place.
- **What follows from the shared parts.** `242-a-body-s-whole-hash-resumes-at-the-parts-it-shares.md` counts them by this
  comparison of bytes. A part behind the first change is matched by its hash, as
  `242-a-body-s-new-parts-are-put-as-one-batch.md` says, and is not put again. A put that is no longer made cannot fail, so
  the failed put of a shared part no longer refuses a call whose read-back finds that part equal. A shared part that is put
  again behind a refused read leaves no alert, no entry and no line.
- **The public verb** starts with nothing kept and hashes every part. `KeptRun::for_one_call` keeps no body, no part hash
  and no hasher, since nothing reads them behind the call.
