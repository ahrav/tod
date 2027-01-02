# An event of the fixed mix holds delivered_by
Area: Measures

This entry replaces the readings of `bytes_per_event` and `hot_bytes` that "bytes_per_event and hot_bytes are measured;
the budget table holds four rows" (`40-bytes-per-event-and-hot-bytes-are-measured-the-budget-table.md`) records,
3812.47488 bytes an event and 381,247,488 bytes, and completes "The fixed event mix, version 1"
(`40-the-fixed-event-mix-version-1.md`). The mix itself, its 100,000 events among them,
stands as that entry states it; no budget changes.

An event of the fixed mix now holds `delivered_by` as `Event::new` stamps it, `DeliveredBy::Unrecorded`, one byte
behind `schema_version`, and is written at stored-form level 2. The mix writes no trace entry. At a head whose stored
bytes equal this change's the footprint reads 3817.472 bytes an event and 381,747,200 hot bytes, against 3812.43392
and 381,243,392 on its base `1ec6a5e1`, each run on a local XFS filesystem with 4,096-byte blocks; the implementing
step recorded neither the head commit of the reading nor a run count, and the entry records totals alone, with no
split between the record store and the blob store. The step is plus 503,808 hot bytes and plus
5.03808 bytes an event, 0.132 percent, one 4,096-byte page above the step of plus 499,712 that the specification's
cost table expects. The base reads one page below the specification's base figure, as the specification says of a
base that holds #70, while the head reads the specification's own figure for this change. These totals do not show
which file holds the extra page; the inference is that the reading moves in whole pages by where the files' ends
fall, so the first byte of body growth costs 123 pages in this reading and 122 in the specification's. The budget of
4,096 bytes an event keeps 278.528 bytes of room.
