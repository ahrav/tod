# The wiring refuses a quarantined record store handle
Area: Workspace

`stores::create` and `stores::open` read the record store's fault behind the adapter's own `create` and `open`.
Each passes the handle that `SqliteStore::create` or `SqliteStore::open` returned to `stores::check_fault`, which
returns `Error::Quarantined(fault)` where the handle's `fault()` names a fault, and `Ok` where it names none. On
`Quarantined` the call returns no `Stores`: `open` drops both handles, and `create` drops the record store's
handle before it makes the blob store, so the root holds `records` alone, as after a `Blobs` error, and a second
`create` or an `open` on that root returns `OneOfTwo`.

The reason is the stores' next cycle. Its record store's `open` runs a checked sync of the store's directory, and
where that sync fails it returns a quarantined handle: a handle that serves every read, answers every commit
`Unavailable`, and names the cause in `fault()`. Handed on as a working store, such a handle would take a kernel's
reads and then refuse its first commit. The wiring answers the fault at the open, where the caller can still
choose what to do with the root.

`Quarantined` is a variant of the wiring's own error. `Records` carries the adapter's `OpenError`, and no variant
of `OpenError` carries a `Fault`; the adapter's error belongs to the record store's crate, which this ticket leaves
unchanged. The variant's text is "the record store's handle is quarantined: " followed by the fault's own text,
which names the phase, the error class and the engine's code.

At this ticket's base `fault()` is unset after a fresh `create` or `open`, so the read changes no outcome of either
call today. The case `mix::on_disk::the_wiring_refuses_a_quarantined_record_store` quarantines an opened handle by
a cause the record store's crate documents, a `meta` row that a peer connection moves after the handle's checks,
and requires `check_fault` to return `Quarantined` with that fault; it requires `Ok` for a fresh handle of
`create` and of `open`, and `open` on a fresh root to return both stores. Its scratch directory is new for each
run (the case's name, the process id and the time in nanoseconds, made by a call that fails where the name
exists) and is removed by name through `stores::remove`.
