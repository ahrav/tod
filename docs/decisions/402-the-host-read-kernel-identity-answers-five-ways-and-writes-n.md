# The host read Kernel::identity answers five ways and writes nothing
Area: Tasks, ledger and gate

Ticket 402 adds the host read `Kernel::identity(task)` in `crates/tod-kernel/src/identity/mod.rs`, compiled in
every build. It gives the execution workspace and the principal of a stored task, as
`402-every-task-s-execution-workspace-and-principal-derive-from-i.md` defines them, through the one constructor
`Identity::of_chain` of the core.

## The read

The read stands inside the kernel's attempt loop in the form of the host read `publish_denial`. One pass reads the
task row, requires it well-formed by `Task::is_well_formed`, walks the task's scope chain with the gate's
`scope_chain` from the task's `scope` to the root, hands the chain's scopes to `Identity::of_chain` by reference,
and ends on the comparison of the version of each row it read with the store's current one. A mismatch starts a
fresh pass. The read names no field of the task but `scope` and the two lease fields that `Task::is_well_formed`
reads. The gate's file keeps every line: `scope_chain` is visible in the crate, and `attempt`, `fetch` and
`unchanged` are private functions of the crate's root, which a child module calls as the gate's module does.

## Its five answers

- **An identity** for a stored, well-formed task whose scope chain resolves: the chain's root as the workspace and
  the task's own scope as the principal.
- **`NotFound`** with the task's key for a task with no stored row, as `publish_denial` answers.
- **`Denied(Read)`** for an ill-formed task row and for a chain that does not resolve: a scope of the chain is
  absent or ill-formed, the chain returns to a scope it holds, or the walk reaches the store's own scope
  `ScopeId::STORE`. It answers `Denied(Read)` for nothing else. A chain that `scope_chain` resolves keeps the
  constructor's five rules, since the walk checks rules that overlap them; the read answers a `None` of the
  constructor over such a chain `Denied(Read)`, as a chain that does not resolve.
- **`Contended`** where rows moved under each of the `ATTEMPTS` passes of the attempt loop.
- **`Unavailable`** for a failed store read, or for a row of another kind under a task or scope key.

An answer rests on rows that held their versions at one instant: the pass ends on the version comparison, and the
comparison covers the task row and every scope row the walk loaded.

## It writes nothing

For an answer and for each refusal, the read commits nothing, puts no blob, sets neither fact of the task, scans no
kind and calls no port but the record store's `get`. The case target `crates/tod-kernel/tests/identity.rs` runs the
read on a kernel whose ports fail every call but the record store's `get` (the support's `uncalled::ports` over
`GetOnly`), and compares the store's snapshot and the commit counts of both kernels' handles across each call.
The identity admits nothing: no verb of the kernel takes an identity as an input of an admission.

## A scope's parent and a task's scope are written once (L3)

No host commit changes a stored scope's `parent`: it is written once, in the commit that creates the scope row, and
every later commit of that row carries the `parent` it read. A task's `scope` is written once, in the commit that
creates the task row. The host act this rules out is a store commit that changes a stored scope's `parent`. No
stored record names a workspace, so that commit would move the workspace of every task under the scope with no write
to those tasks, and each identity of the read would follow it.

The rule binds host code, and no check of the store, the core or the kernel enforces it in this increment: the
record store's `commit` accepts such a put. A test's commit that stages such a row to show an answer is no breach.
At the base of ticket 402 every production writer of a scope keeps the rule: `register` in
`crates/tod/src/serve/setup.rs` and `put_scope` in `crates/tod/src/recovery.rs` put a root under `Expect::Absent`,
`set_paused` in `crates/tod/src/operator.rs` puts the store's own scope row as read with its pause changed, and the
simulation's fixtures put roots and delegated scopes under `Expect::Absent`, the `parent` set in the value that the
creating commit puts. No kernel verb puts a scope row (`acceptance::p6::no_verb_puts_a_scope`). `bind`, the one
kernel put of a new task row, copies the event's `scope`. The doc of `Scope` already asks a host to change a
describing field by a commit that puts the scope as read with that field changed.

A refusal in the store, or a tree test over production puts, comes with the first verb that moves a scope or with
a stored stamp of the workspace on a task.
