# A denied publish is explained by one read beside the unchanged error
Area: Tasks, ledger and gate

After a send that the gate denies, `dispatch` returns `Denied(DenialKind::Publish)` and no other word, so a run
that was denied a send can stay stuck. Ticket 138 adds one value of the core, `tod_core::verbs::Denial`, and one
read of the kernel, `Kernel::publish_denial(task, to)`, which names the rule that denies a send of `task` to `to`.
It builds decision 11 of the scopes specification and the build plan's test N2: "A denied action returns the rule
and what is allowed, and it is never dispatched." This entry extends four entries:
"Fifteen verbs on one handle, split between the run and the host" by the host verb `publish_denial` in the gate
module, "The verbs' types are plain values in `tod_core::verbs`" by the type `Denial`,
"What the other supporting values hold" by `Authority::publish_set`, a reader of `Authority` beside the `can_read`
and `can_publish` it lists, and "Allow, block and defer at `dispatch`" by a read that reports its block as
`Denial::Publish` or `Denial::Chain` and its defer as `Denial::Hold`, with the admission of `dispatch` unchanged.

- **The answer travels beside the unchanged error.** `dispatch` returns what it returned before, and `KernelError`
  and `DenialKind` keep every variant. The two sealed test files build the denial errors as unit values and compare
  them so, and a detail inside the error would change seven of their lines. A note written at a denial would break
  the rule of the tasks, ledger and gate specification that a denied action writes nothing. A read for a denied
  `read` as well would have its test as its one caller. Each of the three was weighed and set aside for these
  reasons.
- **The value.** `Denial` derives `Debug`, `Clone`, `PartialEq` and `Eq` and is `#[non_exhaustive]` on the enum
  alone. It has no stored form, no `serde` derive and no `Display`, and it is no error type.
- **The read is one more verb of the kernel, and it is host-side.** It takes a task id and a destination and no
  lease. It reads the task's row and, through the gate's walk `scope_chain`, the scope rows of the chain, and calls
  no port but the record store's `get`. It stores nothing and shows nothing to a person. It judges no task state,
  lease, fence, operation or payload, so a cancelled task gets an answer. The kernel does not check who calls it. A
  caller that serves a run passes the id of the task whose lease it holds, never an id from a run's bytes. What a
  relay passes on to a run is the relay's ticket's decision (OQ4 of the scopes specification). No verb takes the
  answer as an input.
- **What each variant holds.**
  - `Denial::Hold` answers every destination where the task's row holds both `exposed` and `read_private`, whatever
    the chain grants. It holds nothing, since no grant lifts the hold in this increment. The read answers the hold
    ahead of the chain: a held task can send to no destination, so a list of allowed destinations would mislead it.
  - `Denial::Publish { scope, allowed }` names the first scope, walking from the task's own scope toward the root,
    whose publish set lacks the destination. `allowed` holds the destinations that every scope of the whole chain
    grants, in ascending order of their ids, each once. It is the chain's effective set and never one scope's own
    set; the read computes it over the whole chain, so it equals one scope's own set only where the intersection
    happens to. It may be empty, and it never holds the asked destination. `Authority::publish_set` yields a publish set
    as borrowed ids in ascending order for it; the read set gains no accessor.
  - `Denial::Chain` answers every destination where a scope of the chain is absent or ill-formed or the walk meets
    a scope twice, whatever the loaded scopes grant. It holds no place and no kind of the chain's fault.
- **The answers and their confirmation.** A task with no stored row answers `NotFound` with the task's key, as
  `dispatch` does, from the first read. Each other answer stands only where the task row and every scope row the
  walk loaded, an absent one as absent, still hold the versions the pass read. On a mismatch the pass runs again,
  as `read` does, and after the kernel's attempt bound the read returns `Contended`. A failed store returns
  `Unavailable`. The read never returns `Denied`. The read walks the chain through `scope_chain` as `dispatch`
  does, with no depth bound of its own beyond that walk's stop at the root, an absent or ill-formed scope or a
  repeated id; `allowed` is a subset of one scope's publish set, which one record body bounds. A depth bound
  belongs to a later ticket that applies it to every caller of the walk at once.
- **What an empty answer means.** `Ok(None)` says that no rule of this read denies the destination on the rows as
  they stand. It does not say that a dispatch will be admitted: the rows can change before the mark, and a cause
  the read leaves unexplained can still deny the send. A caller that meets "denied, then an empty answer" twice
  for one operation stops and reports, so that it does not loop.
- **The cause the read leaves unexplained.** An operation to the destination `owner` whose payload lacks a valid
  header is refused with `Denied(Publish)` by the header check that the specification's second pull request adds
  to `dispatch`. That check rests on one operation's bytes, which this read does not take, so it has no variant
  here. This holds whichever of the two changes lands first.
- **A further cause.** A cause behind `Denied(Publish)` that a task and a destination can judge takes one appended
  variant of `Denial`, its branch in the read and one row of the case N2. At this ticket's base no such cause
  stands beyond the hold and the two block rules: the store's pause of ticket 70 has not landed, so no pause
  variant is built. A ticket that lands such a cause after this one adds its own variant and row.
- **The case.** N2 is one more case under package 6's prefix, as
  `acceptance::p6::denial_names_the_rule_and_what_is_allowed` in `crates/tod-kernel/tests/acceptance_p6_denial.rs`.
  The function of `acceptance_p6.rs` that runs every verb gains one row: the read leaves both facts of the task and
  writes nothing.
- **A denied read.** The explanation of a denied `read` is left to the ticket of its first caller.
