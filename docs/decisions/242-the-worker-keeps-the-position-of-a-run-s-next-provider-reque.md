# The worker keeps the position of a run's next provider request
Area: Kernel verbs

`241-provider-call-is-a-second-caller-of-the-model-access-port.md` says that a call with k `request` entries at the
run's first positions reads those k rows. That sentence now holds for the public `Kernel::provider_call` alone. A call
that comes through the relay starts its walk at a position that `Rule` of `crates/tod-kernel/src/worker/relay.rs` keeps
for the run, so the walk reads no row of a request that an earlier call of this worker recorded with an `Ok` commit. It
reads one row more for each `request` entry that stands from the kept position on without a gap: one behind a commit
whose reply was lost, and one for each request that another handle wrote there. The next call alone reads those rows,
since the walk moves the kept position to the free one that it finds. The relay also reads the run's unsettled waits by
key, as before.

- **What is kept.** `KeptRun::next_request` is a number in the worker's memory. It starts at 0 for a new run. A call sets
  it to the position it took, and to the one behind once its `request` commit answered `Ok`. A refused call, a call past
  its limit and a commit whose reply was lost leave it at the position taken.
- **Why the answer is the walk's from 0.** Each position below the kept one held a `request` entry of the run when a call
  of this worker read or wrote it, and no verb of the kernel removes or rewrites a trace entry. The walk itself stands:
  it reads the kept position and each later one until it finds a free one, so it passes over a request that another
  handle wrote in between. The checks of the three end labels at the position taken stand too.
- **What it no longer reads.** The rows below the kept position. A store edited from outside, where such a row is gone or
  names another task, is met by the public verb and no longer by a relayed call.
- **Whose position it is.** `KeptRun` holds the run's id, and `Kernel::charged_provider_call` takes the run from it and
  from no argument beside it. So a kept position, or a kept body, serves the run it was built for.
- **What stays.** No stored form changes. A new worker builds a new run and starts at 0.
