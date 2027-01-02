# What a read returns
Area: SQLite record store

`get` and `scan` decode each row's body as the row's kind and check that the decoded record's key equals the
row's key; `scan` orders by the key bytes, whose order within a kind equals the order of `Key`. Each of the four
indexed reads is one statement that names its index (`INDEXED BY`) and binds its kind code, and the three that
return records order by key, so a read never walks a whole kind and a missing index fails at once; the two paged reads bind the `after` key's bytes, or
a zero-length value where `after` is absent, since a null matches no row. A read is one statement, so it reads
one committed state and returns no partial result; it decodes each row from the engine's bytes as the cursor
reaches it and stops at the first row it refuses. Busy past the timeout, or an interrupted statement, returns
`Unavailable` and leaves the handle usable. A row whose tag is above the binary's level returns `Refused` with a
detail that holds both levels, and a `scan` of its kind fails whole; the row quarantines nothing, since a newer
binary wrote it. The engine's corruption error, a body that does not decode, a key that does not match, a
version below 1, a cell of another storage class, a missing required row, a record that lacks the index entry
its indexed read selected it by, and a summary whose count and time disagree return `Unavailable` and
quarantine the handle. The entry check finds a row an index column names wrongly; a record whose body holds an
entry its column lacks stays outside what a read can find. The summary counts the index columns alone and
decodes no body; its statement adds `HAVING count(*) = count(CASE WHEN typeof(pending_since) = 'integer' THEN
1 END)`, so a time of another storage class beside valid ones leaves no row, which is damage. A versioned put's
`UPDATE` adds `AND typeof(version) = 'integer'`, so a damaged version is never taken for a match and repaired.
`now` reads the clock mark under the same rules, and a missing row or a mark that is no integer of 0 or more is
damage. The adapter copies no stored body: each row is decoded from the bytes the engine returns. The engine
itself loads one cell of a row it steps, up to the connection's `SQLITE_LIMIT_LENGTH`, before `decode`
applies `MAX_BODY_LEN`; a read whose cell passes that limit, or that runs out of memory, returns `Unavailable`
and quarantines nothing. A per-cell bound below the engine's limit needs a layout that stores a body's length
or tag apart from the body, which is a layout step. The adapter's statements
name the schema `main`, as its layout checks do, so a `temp` object can never stand in for a store table; the
statement texts are otherwise those of the specification.
