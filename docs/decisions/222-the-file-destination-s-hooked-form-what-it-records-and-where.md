# The file destination's hooked form, what it records and where its closure runs
Area: File destination

`tod-destination-file` holds a second type beside `FileDestination`: `HookedDestination`, the hooked form, a
wrapper that holds one `FileDestination`, a record of its events, an armed flag and the
caller's closure. It is a wrapper beside the plain form, and no second constructor of `FileDestination`, because
a wrapper leaves every line of the plain form as it stands: `FileDestination`'s fields, its `open`, its `deliver`
and its `lookup` keep their bytes, and so do its unit cases and its suite runs. The wrapper stands in the
adapter's own crate, since an adapter crate depends on no other adapter crate and the drill that uses it is a
command of the binary, and the package `tod` implements no port trait in `src/`.

Its two constructors: `HookedDestination::over` takes an open `FileDestination` behind an `Arc` and shares that
handle, with its mutex and its descriptor, with the handle's other holders; `HookedDestination::open` opens the
file at a path and wraps the new handle. The drill's world calls `over` with the handle that set-up opened, so the
world holds one descriptor of the sink, and a send of the successor lands in the file set-up opened whatever the
sink's path names by then. The holder child is a second process, which reaches the sink by its path alone, so it
calls `open`. The unit case
`a_send_through_the_hook_lands_in_the_file_set_up_opened_whatever_the_sinks_name_holds` of
`crates/tod/src/drill/world.rs` counts one descriptor of the sink in the world's process on Linux, renames the
sink away, places another file under its name and reads the hook's line in the file set-up opened.

What it records, in the order the events occur, under a mutex of its own: `Call::Deliver(id)` as each `deliver`
begins, `Call::Lookup(id)` as each `lookup` begins, and `Call::Synced(id)` once a `deliver` appended its key's
line and that line's data sync returned success, under the file's exclusive lock. `HookedDestination::calls`
returns a copy of the record. A `lookup` answers through the plain form's `lookup`. A `deliver` takes the plain
form's handle and lock and calls the module's own `append_once` and `settle`, as the plain `deliver` does, so a
held key, a partial last line, a failed write, a failed sync and a failed release answer as the plain form
answers them.

Its read and its bound: `HookedDestination::read` returns the metadata of the handle's descriptor and the file's
bytes from its start. It takes the handle's mutex and the file's shared lock, as a `lookup` does, reads at most
`HookedDestination::BOUND` bytes and one more through that descriptor, and answers `Unavailable` for a file longer
than the bound, for a failed lock, read or release, and on a retired handle. `BOUND` is 1,048,576 bytes. A passing
`kill-after-accept` leaves 468 bytes in its sink, two lines of 234 bytes each, read at the seeds 0 to 11, so the
bound stands above two thousand times what a drill writes, and one read holds at most the bound and one byte in
memory. The drill's snapshot takes the sink's lines from this read. No case holds that the read takes the shared
lock: the drill reads the sink behind the holder's end, when no other handle appends, and a read with no lock
differs only beside a live appender, which a case cannot order without a wall-clock bound; a caller that reads
beside a live appender relies on the lock, as the method's rustdoc states.

The same bound holds the hooked form's `deliver` and `lookup`. A `deliver` reads the file's length through the
descriptor under the exclusive lock, ahead of `append_once`, and a `lookup` reads it ahead of the plain form's
`lookup`; where the length stands above `BOUND` the call answers `Unavailable`, appends nothing and leaves its
entry in the record. A `lookup` reads the length before the plain form takes its shared lock, so its read holds
at most the bound and the lines that writers append between the two. The bound holds the holder child as well,
which opens a sink it did not make. The plain form's `deliver`, `lookup` and `find` keep their bytes, so the
service's sink reads its whole file as before. The case
`hooked::a_file_past_the_bound_answers_unavailable_to_both_calls_and_gains_no_byte` fills a file of one held line
with complete empty lines up to the bound, where a lookup answers, adds one byte, reads `Unavailable` from
`deliver`, `lookup` and `read` for the held key and a fresh one with the file's bytes unchanged, and reads both
calls answer again once the file is cut back to its line.

Where its closure runs: after a `deliver` appended its key's line and the sync returned, the wrapper records
`Synced`, copies the record and takes the armed flag in one hold of the record's mutex, under the handle's mutex.
It then releases the file's exclusive lock and the handle's mutex and calls the closure once, with the operation,
its receipt and that copy of the record, which ends in that write's `Synced`. A `deliver` that finds its key's
line returns its
receipt and calls no closure, so the closure runs once for each new key and never for a repeat. The closure runs
outside the file's lock, so inside it a lookup through any handle answers, and a kill of the process inside it
leaves a complete, synced line. `HookedDestination::arm` makes the next `deliver` that appends answer
`OutcomeUnknown` once the closure returns, and the synced line stands: the next `lookup` returns its receipt, and a
repeat `deliver` returns it with no new line. The append that took the flag is the one that loses its answer,
whichever closure returns first, and an arm made while a closure runs goes to the next append. A repeat of a held
key, a lookup and an append that fails leave the flag armed.

What it is for: the drill `kill-after-accept` of `tod drill`. The holder child runs the kernel over the hooked
form with a closure that reports the accepted write and blocks, so the drill kills the holder after the write is
accepted and synced and before the outcome's commit. The world's kernel, the successor, runs over a hooked form
with a closure that does nothing, whose record shows that the successor looks the write up and sends nothing, and
whose arming loses the answer of one accepted write. The service's wiring constructs the plain form alone:
`serve::setup::set_up` opens the sink with `FileDestination::open`, and `serve::wire::service_ports` puts that
handle in the ports. The case `no_file_of_the_service_names_the_hooked_form` reads `src/serve.rs` and every file
under `src/serve/` and finds no name of the hooked form.

The cases of `crates/tod-destination-file/tests/conformance.rs` under `hooked::` run both port suites over two
hooked handles of one file, count the closure (1 for a new key, 0 for a repeat on either handle), read the record
in call order, and run a closure that takes the file's shared lock by a try that does not block on an open of its
own, which must succeed, and then looks the write up through a second handle, which must return its receipt; a
closure that ran under the exclusive lock fails the try, where a plain lookup would wait without end. An armed
write answers `OutcomeUnknown`, runs the closure, and its line stands; two cases hold a closure open on a channel
and read which append loses its answer. A fresh key over a partial last line answers `Unavailable` and a failed
sync answers `OutcomeUnknown`, each with the record `[Deliver]` and no closure run.

This sentence of `216-the-file-destination-is-the-service-s-sink.md`, which keeps its bytes, takes an addition:
"the crate's role is the file destination, which is the service's sink and the destination of the wired tests".
The crate also holds the hooked form, which the drill `kill-after-accept` uses; the service's sink stays the plain
form.
