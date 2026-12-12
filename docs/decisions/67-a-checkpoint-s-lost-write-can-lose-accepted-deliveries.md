# A checkpoint's lost write can lose accepted deliveries
Area: Intake spool

This extends the checkpoint sentences of "The spool takes six file rules". The engine reports no error of an
automatic checkpoint, run by an `append` or an `ack`, nor of the close checkpoint, which the constructor turns
back on. A checkpoint can copy a prefix of the log into the main file and mark it copied before the main file is
synced. Where a page of that prefix fails its write and a later checkpoint's sync succeeds before the log is
reset or removed, the deliveries on that page are lost. A checkpoint error alone shows no loss, and the
position an `append` returned was synced in the log before any checkpoint ran; an error of `COMMIT` itself is
`OutcomeUnknown`. A checked checkpoint policy that keeps the log until the pages are rewritten and synced waits
for the measurement of append latency and file bytes, with the other checkpoint choices.
