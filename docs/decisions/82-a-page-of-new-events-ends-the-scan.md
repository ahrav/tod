# A page of new events ends the scan
Area: Worker loop

This replaces the short-page-only wrap in `82-the-take-in-binds-what-was-left-pending-and-retires-a-cancel.md`.
When arrivals keep every page full, that cursor can pass an unbound event under a pause and never revisit it after
resume. The worker records store time on the first page and wraps after a short page or a full page on which every
event's `created_at` is later than that time. The next scan starts at the first key.

The two parts of #53's OQ6 are binding events left unbound by a pause and retiring pending events of a cancelled
task. The original decision's host-only retire, version guards, ruling, dissent and simulation obligation stand.

The pending-page read replaces the `pending_event_summary`-only use of the pending-source index described in
`56-two-general-indexed-reads-and-eight-index-entries.md`. SQLite's `(pending_source, pending_since)` index
requires a sort for key-ordered pages, so their cost grows with the source's pending backlog. A key-ordered index
would require a layout change; this increment runs no worker over SQLite.
