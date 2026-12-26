# A start drops the cached pages of a store's main file with those of its log
Area: Service

A start that goes on to open the stores has advised the kernel to drop the cached pages of both files of each store
whose log holds bytes, under both leases, or of no file. The two files are the store's main file and its log (`-wal`).
A *start* is the start of `386-a-start-drops-the-logs-cached-pages-under-a-sole-write-lease.md` ("entry 386").

Under entry 386 a start advised the logs alone. It then read a main file from the page cache beside a log from the
volume. On a device that reports a write as done and loses it, those two can be of two ages, and the start paired them.
The runs below had such a device, a kill inside the sync of a log and the leases on; issue 529 holds the measurement. As
the code stood, the start was refused at every try in 11 of 12 runs until the volume was mounted anew, and events handled
ahead of the fault were damaged in 6 of the 12. With the cached pages of the spool's, the record store's and the
compartment's main file dropped by hand ahead of the start, 0 of 3 runs were refused and 0 of 3 had such damage. Three
runs are enough to name the pairing as the cause of the refusals and too few to call the damage ended. The issue leaves
unstated the kernel and the file system of the runs and, for those three, which of the logs held bytes and how the earlier
events were checked. The step below drops a main file only where its log holds bytes, and this entry holds no device run
of it.

## The step

`stores::drop_logs` first takes both leases of each store whose log holds bytes, as before. Then, for each store in that
order, it calls `advise` on the main file and then on the log, the order in which the step takes and reads back a store's
two leases. Behind the last advice of the last such store it reads every lease back. A store whose log is absent or holds
no byte is passed by, with neither file leased or advised, so the cached pages of its main file stay. The log of such a
store gives the start no byte to pair with the main file.

A failed advice on a main file ends the step with `stores::Error::Log`, which holds the main file and the error's kind, as
a failed advice on its log does. The refusal reads `the advice on the log of <main>: <kind>` for both files. The case
`the_steps_refusals_name_the_main_file` pins that text, and the text names the store either way.

## The sentences of landed files

Each file below keeps its bytes. This entry ends two sentences of entry 386:

- Lines 4 to 5: "A start obtains write leases before it asks the kernel to drop cached log pages. After it advises the
  logs, it opens the stores only if every lease still reports a write lease." The start now asks for the pages of the
  main files too, and advises both files of each such store ahead of the read back.
- Lines 36 to 37: "After obtaining both leases for every nonempty log, it calls `advise` on each log's descriptor in the
  same order, and an error ends it with `stores::Error::Log`." The step now calls `advise` on the main file's descriptor
  and then on the log's, and an error of either call ends it so.

This entry widens two sentences. One is of entry 386, lines 150 to 151: "The step covers the kill inside or behind a
refused sync, and no other." The drop of the main file is for a kill on a device that reports a lost write as done. The
other is of `482-a-start-refuses-a-store-whose-main-file-and-log-are-not-of-o.md`, lines 414 to 415: "On
the roads of `setup::judge` and `leased` the step of issue 386 has just advised the system to drop those logs' cached
pages, so the reads can come from the device; the drill's holder runs no such step." The step has now advised the system
to drop the cached pages of those logs' main files as well, so the reads of the main files can come from the device too.

## The form not taken

Dropping neither file. In the measurement the arm with the leases off, in which a start drops nothing, lost nothing in 3
runs of 3, since the page cache still held every byte. That form gives up what issue 386 added the drop for: behind a
sync that failed, a start reads the log as the volume holds it and not as the page cache remembers it.

Dropping every main file at each start, whatever its log holds, is the wider form. Issue 529 leaves it to the decision
panel's ruling, which reads at least six device runs of the step: where a run shows damage in a store that the step passed
by, the wider form takes this one's place.

## Limits

1. On a device that reports a lost write as done, the events of the fault are absent behind a start that drops a file, and
   nothing tells of them. They were absent in every arm of the measurement that dropped a file, in each run read by key.
2. On such a device the drop can itself make a pair of two ages. Where the device lost a pass's writes to a main file and
   reported them done, the page cache holds the one whole copy of those pages, and the step drops it. This is read from
   the code and not measured. Where the log has not started anew since that pass, the index still counts the pass's frames
   as copied, and the read `index` of entry 482 refuses each start; the step of entry 386 kept the cached pages, and the
   start came up. Where the log has started anew, the start reads an older main file beside a newer log, and events
   handled ahead of the fault can be lost or damaged; the reads of entry 482 tell some such pairs. The step of entry 386
   met that second state once the kernel reclaimed the pages or the host restarted.
3. The advice leaves a main file's page that is dirty or mapped when it runs, as it leaves a log's (entry 386, limit 1),
   and its answer names no page that left the cache.
4. This entry states no time for a store's first reads of its main file from the device.
