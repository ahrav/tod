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
steps. A request for region r maps r + 1 regions rounded up to a whole group, and that count must stay at or below
65,535. In groups of 8 regions, the group of a 256 KiB system page, the largest multiple of 8 the 16-bit field
holds is 65,528, so the last region mapped is 65,527. A region holds 4,096 frames. The first region gives 34 of its
4,096 page slots to the index's 136-byte header and holds 4,062 frames, so `walFramePage` puts frame f in region
(f + 33) / 4,096. The last frame of region 65,527 is 4,096 * 65,527 + 4,062. That count stands below 2^32 - 33,
where the 32-bit sum wraps, so the case of that sum stays covered. `room` and `fits` count against `MAX_FRAMES`
through the one function they share, `within`, and the append's reserve of the page count and twice `GROWTH`
stays, so an acknowledgement fits after any append the bound admits. A log of 536-byte frames is now refused past
about 144 GB, and one of 4,096-byte pages past about 1.1 TB.

The bound is the engine's ceiling for a host that maps eight regions a group. A host of 4 KiB, 64 KiB or 128 KiB
system pages maps 1, 2 or 4 regions a group; its last region is 65,534, 65,533 or 65,531, and its engine maps
28,672, 24,576 or 16,384 frames past the bound. So the bound stands at or below every host's engine limit. On such
a host a log between the bound and the host's limit is one the engine maps and `open` refuses, with `Failed` at the
check and code 0: the spool's own writes stop short of it through `room`, so such a log stands for one that
another writer of the file grew, or one the spool's writes grew under the old bound, and every host keeps the one
bound. On a host of eight regions a group the kept connection could not map the index of a log past the bound
under the old bound either. No released spool holds such a log.

The bound caps the main file too. `room` charges the file's whole page count against `MAX_FRAMES` beside the log's
frames and the write's reserve, since one write adds at most the page count before it and 4,655 frames, within the
reserve. With the log empty after `spare`'s checkpoint, an append, which reserves 16,384 frames, finds room while
the file holds at most 268,402,654 - 16,384 = 268,386,270 pages, and an advancing acknowledgement, which reserves
8,192, while it holds at most 268,394,462: about 1.1 TB at 4,096-byte pages. The spool sets no `auto_vacuum`, so
the page count never falls. Past the first count every append answers `LOG_FULL`, and `open` refuses a file past
the second with `Failed` at a step of its own that names the cutoff, changing no file, since no acknowledgement
could release its deliveries; the spool's own appends stop below that count. A budget
for the main file's size belongs to the checkpoint policy of the defect ticket over the three stores.

A host's map count can end the index before the engine's counter does: each 32 KiB region is a mapping of its own,
and with `vm.max_map_count` at 65,530 a bare process met `SQLITE_IOERR_SHMMAP` at region 65,497, about 268,275,678
frames. A write then meets the engine's map error ahead of `LOG_FULL`. Where the commit meets it, as when the
commit's own frames reach a new region, the call answers `OutcomeUnknown` and the handle closes: the engine syncs
the commit's frames in the log before it adds them to the index, so the next open's recovery can read that commit.
Where a statement before the commit meets it, mapping a region that another connection's commit added, the call
answers `Unavailable` and the handle closes. No accepted delivery is lost. A budget for the log's length under a
host's map count belongs to the checkpoint policy of the defect ticket over the three stores.

The case `the_frame_bound_is_the_last_frame_the_engines_unix_index_maps` computes the region of a frame and the
rounded request as the engine's code does and checks that the frame `MAX_FRAMES` maps in groups of 1, 2, 4 and 8
regions and that the next frame's request passes the field in groups of 8. The case
`open_refuses_a_log_whose_frame_count_wraps_the_engines_hash_pages` refuses a sparse log one frame past the new
bound and one at the old bound, and opens one at the new bound. The case
`a_write_that_could_carry_the_log_past_the_bound_is_refused_before_it_writes` answers an append and an advancing
acknowledgement at the new bound with `LOG_FULL` under an open handle, and one write's margin under it takes both.
All three failed on the parent, where the bound was the old one.
