# The spool's writes keep the log within the frame bound
Area: Intake spool

This adds to "The frame guard counts a long log by its header's page size" and to the sentence of "The spool takes
six file rules" on the spool's byte bound: `room` charges the main file's page count against the frame bound, so
that bound caps the main file too, and the disk bounds the rest. The
engine writes a log's frames before it updates the shared index, so the index's limit is no cap on the log's
length, and the spool's own appends and acknowledgements could grow a log past the count of frames that every
later `open` refuses. `append` and the advancing `ack` therefore call `room` inside their `BEGIN IMMEDIATE`
transaction, under the engine's write lock and ahead of their first write statement. `room` reads `PRAGMA
page_size`, `PRAGMA page_count` and the log's length by name, and asks `within`, the function that the frame guard
of `open` counts with, whether the log with the file's page count and 8,192 frames more stays within `u32::MAX -
4096` frames. Where it does not, the call ends the transaction with no write and answers `Refused` with the detail
`LOG_FULL`, "the spool's log has no room for another write": the kind the spool already answers for a write it
cannot take, as with `EXHAUSTED`, and the handle goes on. No type of the frozen contract gains a variant; the
crate's private `Fault` gains `Open`, which answers a failed read of the log's metadata or header as `Unavailable`
and fails the handle, as an engine error does. The check reads the log's length, which the engine keeps when it
reuses a checkpointed log from its start, so the refusal holds until the last handle's close folds the log into
the file and removes it; the next `open` then takes writes again.

The margin is derived from the pinned engine's code. A transaction writes each page it changes into the log once,
since the engine overwrites the frame that an earlier spill of the same transaction wrote, beside one more copy of
its commit frame and at most 123 frames that pad the commit to a sector of up to 65,536 bytes at 536 bytes a
frame. It changes no page past the file's page count after it. An append raises that count by at most 4,531 pages:
4,406 overflow pages for a row under 2,097,152 bytes at 476 bytes a page, the least an overflow page holds; one
overflow page each for the index entry and the source row, whose names run to 256 bytes; and 41 pages for the
balance of each of its three b-trees, two at each of 20 levels and one for a new root. An acknowledgement's
`UPDATE` rewrites the source row at its size, since every position is an eight-byte integer, and its `DELETE`
frees pages; a balance of the index's interior pages during the delete takes pages from the freelist that the
emptied leaves and the deleted rows' overflow pages feed. That last step is argued from the engine's allocator,
and no case measures it. One write so adds at most the page count before it and 4,655 frames, and 8,192 stands
above that. A log whose engine frame count is below its length grows by less than the margin, so the check reads
more frames than the engine would add.

The case `a_write_that_could_carry_the_log_past_the_bound_is_refused_before_it_writes` makes its log as the case
of the header's page size does, a sparse file of 1,024-byte pages, under an open handle: at `MAX_FRAMES` frames
and one frame short of room for the margin, an append and an acknowledgement each answer `LOG_FULL` and the log
keeps its length; one write's margin under the bound, both take the write. With the two calls of `room` taken out,
the append at the bound took a position.
