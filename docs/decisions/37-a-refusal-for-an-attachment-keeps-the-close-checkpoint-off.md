# A refusal for an attachment keeps the close checkpoint off
Area: SQLite record store

This entry replaces the exception of "A refusal closes without the checkpoint from the first check", which gave a
refused connection back the caller's close checkpoint setting wherever the main file's log read absent or empty.
That setting covers every pager of the connection, and the main log's length says nothing of an attached
database's log: a caller connection with an attached database in write-ahead-log mode at `synchronous=OFF`, whose
log held a peer's commit made at FULL, was refused at "check for attached databases" and its close folded the
attached log unsynced and removed it. A refused connection now takes back the caller's setting only where it has
no attached database and the main log reads absent or empty; a connection with an attachment closes without the
checkpoint, so the attached log keeps every frame it holds. The case
`an_attachment_refusal_keeps_the_attached_log_beside_an_empty_main_log` of `tests/admission.rs` shows the attached
log's bytes unchanged after the refusal. The change is to `SqliteStore::settle` and the rustdoc of
`from_connection`, both of the store file unit's admission, by the lead's ruling on finding C9 of the record
store's closing round.
