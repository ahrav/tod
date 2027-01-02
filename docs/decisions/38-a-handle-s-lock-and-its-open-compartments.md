# A handle's lock and its open compartments
Area: Local blob store

One mutex guards a handle's compartments, held through a building's syncs and through a `BEGIN IMMEDIATE` that
can wait the 5-second busy timeout, so a put that waits on another process's writer in one compartment delays
the handle's calls in its other compartments; a worker that needs them apart takes a handle of its own. While a
compartment is open its log grows to the engine's default automatic checkpoint threshold of 1,000 frames, about
1 MiB at 1,024-byte pages, or to its largest transaction where that is larger, and is reused from its start
after a checkpoint rather than truncated; a reader that holds a snapshot holds back that reuse, and an adopted
connection keeps its own checkpoint settings. The engine tries an automatic checkpoint after a commit that
leaves the log at 1,000 frames or more, so with 1,024-byte pages and steady small puts a checkpoint, with its
writes and syncs, runs inside a put about once for each MiB written; a reader that holds a snapshot can make it
stop short and run again at later commits. Its shared-memory index takes 32 KiB for each region.
`journal_size_limit` trims the retained log at an eligible reset and is the lever beside the page size where a
reading asks for one. A connection handed to `adopt` on a shared cache shares its pager's synchronous level
with its peers, which can lower it after `adopt` reads it back; the lazy open uses a private cache.
