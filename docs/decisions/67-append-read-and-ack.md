# `append`, `read` and `ack`
Area: Intake spool

`append` answers a failed handle first, then refuses a payload over 1,048,576 bytes and more than 65,280
subjects, then runs one `BEGIN IMMEDIATE` transaction that raises the source's `last` by one (a new source
gets the row `(name, B + 1, B)`) and inserts the delivery at the new `last`, and returns the position after
`COMMIT`. A busy lock at a write's start or in a read is `Unavailable` and leaves the handle usable; another
engine error before `COMMIT` is `Unavailable` and an error of `COMMIT` is `OutcomeUnknown`, and both close the
handle.

`read` runs in one read transaction. It takes the source's `(last, acked)`, refuses an `after` above `last`,
starts after the greater of `after` and `acked` and builds its answer through `Batch::new`. `Batch::new`
accepts gaps, so the damage rule is the spool's own: the rows must be exactly the positions `start + 1` to
`start + n`, with `n` the lesser of `max` and `last - start`, and a stored text or id that the core's
constructors refuse is damage as well. Damage answers `Unavailable` and closes the handle. The one read
transaction is a correctness rule: with two, another handle's `ack` between them would read as damage and
close a healthy handle. `read` and `ack` have no public inherent form; a caller reaches them through the port.

`ack` reads `acked` without a transaction and returns at once for a `through` at or below it, so a repeat, an
earlier position and an idle poll take no write lock. Otherwise one `BEGIN IMMEDIATE` transaction reads the
positions again, refuses a `through` above `last` with a rollback, and sets `acked` and deletes the source's
deliveries at or below `through` before `COMMIT`. Every connection waits on a held lock through the engine's
default busy handler, which sleeps with a growing backoff and keeps no queue, so under producer load an `ack`
can wait its whole busy timeout and answer `Unavailable`; the kernel's next chunk acknowledges again. Calls on
one handle run one at a time behind its mutex, and the busy timeout bounds each call's wait for the engine's
lock alone, so each producer thread takes a handle of its own.
