# Six ports are called at M0 and thirteen are provisional
Area: Ports

The core's ports number nineteen at M0, each in its own file of `crates/tod-core/src/ports/` named by its port
key, with an in-memory adapter, a public suite and one case `conformance::<port_key>::in_memory`: the six called
ports stand now, and the thirteen provisional ones come with their own ticket. Six are called at M0,
because a kernel verb or a sealed invariant case calls them, and the sealed cases fix their contract:

| Port | Key | Methods |
|---|---|---|
| `RecordStore` | `record_store` | `now`, `get`, `scan`, `commit` |
| `BlobStore` | `blob_store` | `put`, `get` |
| `Clock` | `clock` | `now` |
| `Entropy` | `entropy` | `next_u128` |
| `Intake` | `intake` | `read`, `ack` |
| `Destination` | `destination` | `deliver`, `lookup` |

Thirteen are provisional until their first real adapter. Each gets one or two methods, an in-memory adapter, a
suite and one case; adding a method later is free, and removing or redefining one takes a new entry here:

| Port | Key | Methods |
|---|---|---|
| `Router` | `router` | `route(&Event) -> Route`, with `Route::Task(id)` or `Route::New` |
| `WorkQueue` | `work_queue` | `next() -> Option<TaskId>`, a hint only |
| `TaskEngine` | `task_engine` | `claim(task, worker) -> Option<FencingToken>` |
| `Runner` | `runner` | one submit method keyed by the wake's correlation id, returning `Submitted::{New, Duplicate}` |
| `ModelAccess` | `model_access` | the same |
| `Sandbox` | `sandbox` | the same |
| `Compute` | `compute` | `provision(owner, until)`, `release(instance)` |
| `Secrets` | `secrets` | `get(scope, name) -> Option<Secret>` |
| `Search` | `search` | `index(compartment, key, text)`, `query(compartment, text, limit)` |
| `Memory` | `memory` | `remember(&Claim)`, `recall(compartment, subject)` |
| `Tracker` | `tracker` | one keyed read of an item |
| `VersionControl` | `version_control` | one keyed read of a change under review |
| `FailureBundles` | `failure_bundles` | one keyed read of a failure bundle |

The first router, work queue and task engine are the kernel's own verbs over the record store, so those three
traits stay provisional: a second port in the step's path would split the one commit that marks an event handled
with its continuation (I1). The provisional ports speak of items, comments, labels and states; of repositories,
commits, changes under review and reviews; of build, seed, invariant and artifact locations, and name no vendor.
A provisional port joins the wiring when a verb first calls it. This entry names all nineteen, so the ticket that
adds the thirteen adds their files and cases and no entry.
