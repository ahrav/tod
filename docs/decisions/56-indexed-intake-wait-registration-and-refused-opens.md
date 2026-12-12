# Indexed intake, wait registration and refused opens
Area: Tasks, ledger and gate

This entry revises "Two general indexed reads and eight index entries". Intake completes every delivery lookup
for a chunk before putting its first payload. A failed lookup therefore leaves no blob from that attempt. The
in-memory store keeps an ordered set of `(delivery ID, event ID)` pairs alongside its rows. An accepted event
put updates both under the same lock, including when the delivery ID changes. A delivery lookup seeks to the
first event ID for that delivery and reads that row's current version. This avoids a history walk for each new
arrival at the cost of one index entry per event.

Wait registration accepts a first-page match immediately. For a match on a later page it starts again and
requires the same ID and version, since a single peer commit can insert events on both sides of the previous
cursor. While the wait is absent, a matching completion cannot be bound away or handled. The confirmed event
was therefore the first eligible one at the start of the confirming walk. A competing registration still
conflicts on the absent wait. The retry limit also bounds the number of walks.

For the SQLite adapter this replaces the empty-log exception in "A refusal before `FULL` reads back keeps the
close checkpoint off, and a link at the name is refused". A refused connection leaves its close checkpoint off:
the log can gain committed frames between a length check and close. Empty-log cleanup requires an exclusive
main-file lock and a fresh check of the log while that lock is held. If a peer holds the lock or has written
frames, cleanup leaves the files for SQLite.
