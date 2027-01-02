# Port traits are synchronous and object-safe
Area: Ports

Every port is `pub trait <Name>: Send + Sync` with `&self` methods, no generic parameter and no associated
type, so `Arc<dyn <Name>>` holds any adapter and one wiring struct can hold a field for each port. A method
reads, writes or submits, then returns: work that outlasts a call is submitted under a correlation id, and its
completion arrives later as an intake event (C9). The core holds no async runtime, so the kernel's verbs stay
plain functions over plain calls; a real adapter that does I/O blocks the calling thread, or drives its own
runtime inside the call, behind the same trait. A method returns its value or a `PortError`, the record store's
commit its `CommitError`; `Clock::now` and `Entropy::next_u128` return their value alone, since a clock reading
and a random draw have no failure the kernel could act on. No adapter type crosses a port. Each in-memory
adapter keeps its state behind one `Mutex` of its own and reads through a poisoned lock, starts no thread, holds
no process-wide state, and iterates a `BTreeMap` or a `Vec` only, so every run of a seed sees one order (C10).
An in-memory adapter states an internal invariant, such as a generated receipt within its bound or a delivery's
ordinal of at least 1, with `expect`, so a broken invariant stops the test at its cause and no adapter reports a
failure kind it does not model.
