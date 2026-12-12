# The engine loads a stored cell up to its own bound
Area: SQLite record store

By the lead's ruling of 2026-12-10 on the closing round of the record store's pull request, this entry
withdraws "The engine's length limit bounds one stored cell" and replaces it. That entry had `from_connection`
set the engine's length limit on each handle's connection through `rusqlite`'s `limits` feature and read the
engine's refusal of a longer value as damage. The round showed what the limit costs: `create` returned a handle
without it, the setting ran after a statement that loads the schema, the engine's refusal of a long value and
of a long statement were both read as stored damage, and the bound did not hold while the engine seeks and
compares rows. The limit, the feature and their case are gone, and the three sentences that entry replaced stand
as they were written.

The bound on a stored body is the adapter's: `put` refuses a body above `MAX_BODY_LEN`, as `encode` does, so the
adapter never writes a longer cell. A stored cell above `MAX_BODY_LEN`, which only a writer outside the adapter
can make, is loaded by the engine up to the engine's own bound before the adapter refuses it as damage at
`decode`. The case `an_oversized_stored_body_is_damage` stores bodies one byte past `MAX_BODY_LEN` and twice
that bound and reads each as damage with the adapter's own code 0. An engine error with the code for a value
too long keeps its class from the engine's primary code, as every other engine error does.
