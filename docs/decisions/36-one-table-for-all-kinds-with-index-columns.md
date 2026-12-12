# One table for all kinds, with index columns
Area: SQLite record store

The layout's first step makes one `record` table for all eleven kinds, keyed by `(kind, key)`, `STRICT` and
`WITHOUT ROWID`, and a one-row `meta` table that holds the layout number, the form level and the clock mark.
The five nullable columns of `record` carry what the indexed reads of a later unit search, and each of the
four partial indexes tests only whether its column is set, so the layout names no kind code.
`record_delivery` holds every event, since every event has a delivery id, and grows with history; the other
three hold the working set alone (pending events, and open waits). One table keeps a transaction over records
of several kinds one engine transaction over one b-tree, and a new kind needs no layout step. The application
id is `0x546F6452` (1416586322); `user_version` is the layout number. A new store's `meta` row records form
level 1, a private constant of the crate that stands for the core's stored-form level until the unit that
compares the level reads the core's constant.
