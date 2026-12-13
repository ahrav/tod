# An append reserves the room of the acknowledgement that drains it
Area: Intake spool

This replaces the reserve of "The spool's writes keep the log within the frame bound", where `room` charged an
append and an advancing acknowledgement the same page count and 8,192 frames. The page count is a property of the
file that no close lowers, so an append at the bound could raise it past the point where an acknowledgement's
reserve fits beside an empty log: the spool then took no write and no acknowledgement, and its deliveries could
not drain. An append now reserves the page count and twice `GROWTH`, and the advancing acknowledgement the page
count and `GROWTH`. The entry derives that one write raises the page count by at most 4,531 pages, under
`GROWTH`, so after any append the bound admits, an acknowledgement fits beside an empty log. Where the page count
alone refuses an append, the refusal holds after the last close too, and the producer keeps the arrival for the
replacement spool, as with `EXHAUSTED`; the acknowledgements still drain the spool.

`within` answers that a reserve above the bound leaves no room before it reads the log's header, so an absent or
empty log answers `LOG_FULL` there and keeps the handle, where it failed the handle at the header's read. The
handle holds its frame bound as a field, `MAX_FRAMES` in every handle the crate makes, which the unit tests lower.

The case `an_append_at_the_bound_leaves_room_to_acknowledge_it` lowers the bound to the file's pages and twice
`GROWTH`, takes an append of a full payload, sees the next append refused, and after the last close acknowledges
the delivery and reads it released. With the old reserve and the bound at its cutoff, the acknowledgement after
the close answered `LOG_FULL`. The case `a_reserve_above_the_bound_answers_before_the_header_is_read` failed on the
parent at the header's read of an absent log.
