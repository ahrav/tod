# begin_run stores a run's checkpoint once, as ids and state names
Area: Kernel verbs

Decision 14 of the specification in issue 72. `Kernel::begin_run(lease, run, jobs)`, in
`crates/tod-kernel/src/context/`, is a host verb: the host calls it at a run's start with the run id it minted
for the run, apart from the runner's correlation id, and with each of the task's jobs beside its probe.

1. The lease read of `reserve_spend`, in `renew`'s order: an absent task `NotFound`, a cancelled one
   `TaskCancelled`, a stale token `LeaseLost`, a token no claim granted `NotLeased`, a task that is not `Running`
   `IllegalTransition`. `renew`, `reserve_spend` and the two verbs of this ticket share one helper for it.
2. A key read of the entry at the run's checkpoint id. Where it stands, the call returns its id and writes
   nothing, so a repeat and a second kernel handle keep the first checkpoint.
3. `wake_context` of the lease's task; its refusals, `Denied(Read)` among them, are returned as given.
4. The rendered bytes go into the blob store of the task row's compartment, and the entry commits under absent with
   no fence, cost zero and no version. Where another call took the id first, the call returns the id.

**The lines.** In order: operations stored `Unknown`, by id; operations `Dispatched`, by id; jobs probed unknown,
then gone, in the order given; operations `Intended`, then `Failed`, then `Confirmed`, each by id; jobs probed
live, in the order given; `Open` waits by correlation id, then the others by correlation id; pending events by id.
A line is a kind word (`operation`, `job`, `wait`, `event`), a space, the id in lowercase hexadecimal at full
width (64 digits for an operation id, 32 for the others), a space, the state's variant name as the code spells it
(`Pending` for an event) and a line feed. The state names come from explicit matches with no wildcard arm, so a
state added later fails the build here. The checkpoint holds no destination, receipt, locator, version text or raw
id byte: it names what is uncertain first, and the run reads every other fact through its replies and `read`.

**Why stored once.** A request's prefix is the instruction text and the stored checkpoint. A confirmed operation
or a bound event between two requests changes the wake context and leaves the stored checkpoint as it was, so
request n + 1 keeps request n's bytes whole and a provider's cached prefix stays valid.
