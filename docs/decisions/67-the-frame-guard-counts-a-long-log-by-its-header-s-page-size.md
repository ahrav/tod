# The frame guard counts a long log by its header's page size
Area: Intake spool

This replaces the sentences of "The kept connection's guards, the frame bound and the committed page count" that
count every frame at 536 bytes whatever page size the log header names, that say the guard reads no byte of the
log, and that refuse a log of 4,096-byte pages past about 2.3 TB. The spool's own writes can grow a healthy log of
the main file's pages past that length while a reader holds back the checkpoint, and an accepted delivery in it
would then be unreadable after a restart. The frame guard still counts whole frames at 536 bytes first, and a log
within `u32::MAX - 4096` such frames is admitted with no read of its header. For a longer log it reads the log's
32-byte header and counts frames of the main file's `PRAGMA page_size` and their 24-byte headers where the open
log still holds the length `sound` read and the header holds the engine's magic, in either byte order, the
format version 3007000, the checksum of its first 24 bytes and that page size; the engine reads frames of the
size its accepted header names, so the count is never below the engine's. A header that fails any of these,
or names another page size, keeps the 536-byte count and its refusal. A failed open or read of the header
answers `Failed` at its own step, "read the log's header", with the system's code, so no read error reaches the
check's step, where code 5 reads as busy. The read opens the log by name, as the check's other reads do, under
the one-user rule. The case `a_long_log_is_counted_by_the_page_size_its_valid_header_shares_with_the_main_file`
builds its logs as sparse files of 1,024-byte pages, so the longest, about 4.5 TB, stays under the file limit
of ext4 with 4 KiB blocks.
