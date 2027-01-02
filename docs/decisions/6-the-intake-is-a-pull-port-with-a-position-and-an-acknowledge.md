# The intake is a pull port with a position and an acknowledgement
Area: Ports

`Intake`, in `crates/tod-core/src/ports/intake.rs`, has `read(source, after, max)` and `ack(source, through)`.
The kernel pulls: it reads a source's deliveries after the position its `SourceCursor` stores, commits the new
events with the cursor in one store commit, and then acknowledges through the position that commit reached. The
source keeps every delivery until it is acknowledged, so a crash between the read and the commit loses nothing,
and a crash between the commit and the acknowledgement only repeats deliveries that the kernel dedupes by
`DeliveryId` (I1). A source never waits on the kernel and needs no worker to keep its deliveries, which is what
lets a burst arrive while the service is stopped (I5). How a pushed source hands its bundles to such a log is
left to a later package (OQ3), and this port adds nothing for it.

`read` returns up to `max` deliveries after the greater of `after` and the acknowledged position, in push order,
and consumes nothing, so a repeated read returns the same batch. A batch may hold fewer than `max` deliveries, as a
source that pages its answers does, but it holds at least one when `max` is above zero and a delivery stands past
that start, so only an empty batch shows the source drained and the kernel reads until one comes back empty. A
`Batch` holds the read's `Arrival` values in push order and the position the read reached: the last arrival's, or
the position the read started after when it returned none, so an empty read keeps the position. The kernel
acknowledges through that one position, so a batch carries no position for each arrival. An adapter crate builds
its batch with `Batch::new(start, entries)`, from the read's effective start and the arrivals it returns, each
with its position, and a reader takes `arrivals()` and `position()`. `Batch::new` derives the batch's position
from the last entry, or keeps `start` for none, and returns `None` unless the positions rise strictly from
`start`, gaps allowed, so a batch never ends at a position unrelated to its arrivals. It cannot check that the
adapter passed the source's true positions, the true effective start or every eligible delivery; the public
suite checks those. This checked form replaces the first draft's `Batch::new(arrivals, position)`, which took
the position as given and let a batch end at a position unrelated to its arrivals. `ack` is idempotent and moves the acknowledged position only forward. The
caller reads after `Position::START` or a position that a read of the same source returned, and acknowledges only
such a position, after it has committed the deliveries through it: a `Position` names no source, so the port
cannot check where a position came from. A read after a position past every position the source has reached
may be refused as `Refused`. An `Arrival`
carries the source's delivery key, a kind, subjects, the raw
payload bytes and, where the source knows them, a correlation id and a task; it is built by `Arrival::new(key,
kind, subjects, payload)` with `with_correlation_id` and `with_task`, and read through accessors, so the sealed
test file builds one without a struct literal. The kernel stores the payload by its hash and never parses it.
`COMMIT_BOUND` (30) is the most events one intake commit holds; it is its own constant, apart from the store's
transaction bound, because a chunk takes one put for each event and one for the cursor, and 30 keeps a chunk
under half of 64.

`InMemoryIntake` keeps a log for each source. A source needs no registration at the adapter: one with no push
and no ack reads from the start as an empty log at `Position::START`, and `acked` returns the start for it, since the kernel registers a
source by a store commit of its cursor. `push(source, arrival)` appends a delivery and returns its position,
numbered from 1; a repeat is a second push under the same key and a second delivery. `fail_next_reads(source,
n)` makes the next `n` reads of that source fail as `Unavailable` and change nothing; each call sets the count,
replacing one still armed, and `n` of 0 disarms the source. `read` refuses, as `Refused` and
changing nothing, an `after` past both the source's last delivery and its acknowledged position, an unregistered
source's included, and an armed failure answers before that check. `acked(source)` gives the
highest acknowledged position and `delivered_through(source, position)` the delivery keys at or before a
position, in push order. The adapter models no failed acknowledgement. It keeps an ack past a source's last
delivery as given, so `acked` reports it and the pushes it reaches are never read: a kernel that acknowledges a
position no read returned then fails the I1 cases, which read `acked` and `delivered_through`, where a clamp would
hide it. The suite, `conformance(intake, push, run)`, pushes five arrivals, whose keys run out of push order, and
a sixth with a fresh key through the caller's `push` into a source it names from `run`, and one arrival under the
first arrival's key into a second source. It learns each position by a read of one delivery, so it fixes no
numbering of positions, and collects longer reads by reading until an empty batch. It asserts three of the four
rules of the port: reads after a position in order, an empty read that keeps the position, an acknowledged
delivery that is not returned again, and, with the ways around them, the bound `max`, a read that consumes
nothing, an earlier ack that moves nothing back, bounded reads after a position and below the acknowledgement that
leave deliveries unread, and a second source whose deliveries and acknowledgement stay its own. The fourth rule,
a failed read that changes nothing, needs the in-memory control, so the core's case asserts it, with the three
controls, an unregistered source, reads refused past the last delivery, an ack past the last delivery, a re-armed failure count, and a key pushed again
while pending and after its acknowledgement.
