# After a failed sync inside `COMMIT`
Area: Local blob store

One limit stands: after a failed sync inside `COMMIT`, no live handle sees the transaction, but a later
recovery of the file may apply it. The record store reports that as `Unavailable`; the blob store reports it as
`OutcomeUnknown`, since a later read may find the payload. A transaction that recovery applies has had no sync
of its own; the first put of each handle into the compartment syncs the log before it acknowledges anything, as
"Two durability modes" states.
