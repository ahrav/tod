# The frame bound stands at the engine's Unix index limit
Area: Intake spool

This replaces the frame bound of `u32::MAX - 4096` frames wherever an entry of this area names it: "The kept
connection's guards, the frame bound and the committed page count", "The frame guard counts a long log by its
header's page size", "The spool's writes keep the log within the frame bound", "Both size guards run before the
check's first read, whatever the log holds", whose `u32::MAX` it lowered, and "What the spool defends". That bound
came from the 32-bit sum of `walFramePage` alone. The pinned engine's Unix index stands lower: `unixShmMap` keeps
its count of mapped 32 KiB regions in the 16-bit `nRegion` field and rounds each request up to a whole group of
`max(1, system page size / 32 KiB)` regions, so a request past 65,535 regions wraps the count where a clean error
was due. A log the old bound admitted could pass `room` and `fits` and then fail or stall in the kept connection
while the engine mapped its index.

`MAX_FRAMES` is now `4_096 * (u16::MAX - 8) + 4_062`, 268,402,654 frames, derived from the engine's code in four
steps. A group of 8 regions, the group of a 256 KiB system page, rounds the count to a multiple of 8, and the
largest multiple of 8 the 16-bit field holds is 65,528, so the last region mapped is 65,527; smaller pages round to
fewer regions and map that region too. A region holds 4,096 frames. The first region gives 34 of its 4,096 page
slots to the index's 136-byte header and holds 4,062 frames, so `walFramePage` puts frame f in region (f + 33) /
4,096. The last frame of region 65,527 is 4,096 * 65,527 + 4,062. That count stands below 2^32 - 33, where the
32-bit sum wraps, so the case of that sum stays covered. `room` and `fits` count against `MAX_FRAMES` through the
one function they share, `within`, and the append's reserve of the page count and twice `GROWTH` stays, so an
acknowledgement fits after any append the bound admits. A log of 536-byte frames is now refused past about 144 GB,
and one of 4,096-byte pages past about 1.1 TB. A log between the two bounds is refused at `open`; the kept
connection could not map the index of such a log under the old bound either, and no released spool holds one.

A host's map count can end the index before the engine's counter does: each 32 KiB region is a mapping of its own,
and with `vm.max_map_count` at 65,530 a bare process met `SQLITE_IOERR_SHMMAP` at region 65,497, about 268,275,678
frames. The engine then answers an error, the handle fails with `Unavailable`, and no accepted delivery is lost; a
budget for the log's length under a host's map count belongs to the checkpoint policy of the defect ticket over the
three stores.

The case `the_frame_bound_is_the_last_frame_the_engines_unix_index_maps` computes the region of a frame and the
rounded request as the engine's code does and checks that `MAX_FRAMES` is the last frame mapped in groups of 1, 2, 4
and 8 regions and that the next frame's request passes the field in groups of 8. The case
`open_refuses_a_log_whose_frame_count_wraps_the_engines_hash_pages` refuses a sparse log one frame past the new
bound and one at the old bound, and opens one at the new bound. The case
`a_write_that_could_carry_the_log_past_the_bound_is_refused_before_it_writes` answers an append and an advancing
acknowledgement at the new bound with `LOG_FULL` under an open handle, and one write's margin under it takes both.
All three failed on the parent, where the bound was the old one.
