# begin_run stores a run's checkpoint once, as ids and state names
Area: Kernel verbs

Decision 14 of the specification in issue 72. `Kernel::begin_run(lease, run, jobs)`, in
`crates/tod-kernel/src/context/`, is a host verb, one more of "Fifteen verbs on one handle, split between the run and the host"
(`7-fifteen-verbs-on-one-handle-split-between-the-run-and-the-ho.md`), on the run's side under its lease: the host
calls it at a run's start with the run id it minted
for the run, apart from the runner's correlation id, and with each of the task's jobs beside its probe.

1. The lease read of `renew`, in its order: an absent task `NotFound`, a cancelled one `TaskCancelled`, a stale
   token `LeaseLost`, a token no claim granted `NotLeased`, a task that is not `Running` `IllegalTransition`.
   `renew`, `begin_run` and `model_call` call one helper for it, `running` in `crates/tod-kernel/src/leases/`.
   `reserve_spend` gives the same refusals in the same order through code of its own: `reserve_placed` fetches
   the task row in each plan and passes it to `reservation_scope` in `crates/tod-kernel/src/spend/`, which also
   answers the task's scope.
2. A key read of the entry at the run's checkpoint id. Where it stands and names the lease's task, the run and
   the checkpoint label, the call judges the scope chain's read authority over the task's compartment, as
   `wake_context` does (`Denied(Read)` otherwise, by the decision panel's ruling), then returns its id and writes
   nothing, so a repeat and a second kernel handle keep
   the first checkpoint; an entry there that names another task, run or label is `WrongTask`. The caller mints a
   fresh run id for each run of a task.
3. `wake_context` of the lease's task; its refusals, `Denied(Read)` among them, are returned as given. An
   operation or a wait of the wake context in a compartment other than the task row's is `WrongTask`, with
   nothing written, since the checkpoint lists every row and holds no row of another compartment.
4. The rendered bytes go into the blob store of the compartment of the task row that `wake_context` read and
   authorized, and the entry, which names that row's task, scope and compartment, commits under absent with no
   fence, cost zero and no version. Where another call took the id first, the call reads the winner back and
   returns the id once it names the lease's task, the run and the label; a port failure of the write is the
   kind with an empty detail.

**The lines.** In order: operations stored `Unknown`, by id; operations `Dispatched`, by id; jobs probed unknown,
then gone, in the order given; operations `Intended`, then `Failed`, then `Confirmed`, each by id; jobs probed
live, in the order given; `Open` waits by correlation id, then the others by correlation id; pending events by id.
A line is a kind word (`operation`, `job`, `wait`, `event`), a space, the id in lowercase hexadecimal at full
width (64 digits for an operation id, 32 for the others), a space, the state's variant name as the code spells it
(`Pending` for an event) and a line feed. The state names come from explicit matches with no wildcard arm, and the
probe's names deny the wildcard lints, so a state added later fails the build here. The checkpoint holds no destination, receipt, locator, version text or raw
id byte: it names what is uncertain first, and the run reads every other fact through its replies and `read`.

**One reserved buffer.** By the decision panel's ruling on this pull request, the checkpoint is rendered into one
buffer whose room is reserved fallibly. `begin_run` sorts the wake context's rows in place, walks the lines once
to sum their lengths, reserves exactly that many bytes, and walks the same lines again to write them, so the
render makes one allocation, of the checkpoint's own length, beside the rows that `wake_context` holds, and the
rows are released before the blob put. A refused
reservation is `KernelError::Trace(TraceError::PromptTooLarge)`, the answer the rebuild of a prompt gives for a
refused reservation (`39-a-model-request-is-a-trace-entry-whose-payload-is-a-manifest.md`), returned before the
blob put and the commit, so no blob and no row is written. As in that entry, the refusal stands for a failed
reservation alone: it sets no bound on a checkpoint's or a prompt's bytes, `wake_context`'s own collection of the
rows stays as issue 57 has it, a blob adapter's copy of the bytes is the adapter's, and an allocator that
overcommits memory can grant a reservation the host cannot back. The case stands in a test binary of its own,
`crates/tod-kernel/tests/checkpoint_reservation.rs`, which installs a global allocator that refuses, on the
thread that arms it, a byte-aligned request of at least a given size. This adds to the sentence of entry 39 on
`crates/tod-core/tests/rebuild_reservation.rs`: the two test binaries are the workspace's files that hold
`unsafe`, and as integration tests they stand outside the libraries' `#![forbid(unsafe_code)]`. The case refuses
a request of the checkpoint's length and sees the typed answer with no blob put and no row; with room for one
byte more the same call stores the checkpoint, of exactly the refused length.

**Why stored once.** A request's prefix is the instruction text and the stored checkpoint. A confirmed operation
or a bound event between two requests changes the wake context and leaves the stored checkpoint as it was, so
request n + 1 keeps request n's bytes whole and a provider's cached prefix stays valid.
