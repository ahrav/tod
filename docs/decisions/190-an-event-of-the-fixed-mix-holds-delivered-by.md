# An event of the fixed mix holds delivered_by
Area: Measures

This entry replaces the readings of `bytes_per_event` and `hot_bytes` that "bytes_per_event and hot_bytes are measured;
the budget table holds four rows" (`40-bytes-per-event-and-hot-bytes-are-measured-the-budget-table.md`) records,
3812.47488 bytes an event and 381,247,488 bytes, and completes "The fixed event mix, version 1"
(`40-the-fixed-event-mix-version-1.md`). The mix itself, its 100,000 events among them,
stands as that entry states it; no budget changes.

An event of the fixed mix now holds `delivered_by` as `Event::new` stamps it, `DeliveredBy::Unrecorded`, one byte
behind `schema_version`, and is written at stored-form level 2. The mix writes no trace entry. At this change's head
the footprint reads 3817.472 bytes an event and 381,747,200 hot bytes, against 3812.43392 and 381,243,392 on its base,
each run on a local XFS filesystem with 4,096-byte blocks. The step is plus 503,808 hot bytes and plus 5.03808 bytes an
event, 0.132 percent, one 4,096-byte page above the step of plus 499,712 that the specification's cost table expects.
The base reads one page below the specification's base figure, as the specification expects of a base that holds the
smaller writes of an earlier change, while the head reads the specification's own figure for this change: the page that
the earlier change saved on the base is not saved once each event body grows by one byte. The reading moves in steps of
a page, so a one-byte growth of the body costs 122 or 123 pages by where the files' ends fall. The budget of 4,096 bytes
an event keeps 278.528 bytes of room.
