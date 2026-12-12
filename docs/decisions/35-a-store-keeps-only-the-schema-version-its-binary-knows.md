# A store keeps only the schema version its binary knows
Area: Ports

This entry replaces one sentence of "The suite's fixtures hold what a lossy store would change": its words that
the changed puts under `Version(1)` "now also raise the schema version". The suite's helper that changes a record
before those puts now leaves `schema_version` at `SchemaVersion::INITIAL`. An adapter can store only a shape
its binary knows: a record at a later schema version has fields this binary cannot name, so storing it would
drop them. Both adapters therefore refuse a put whose record's `schema_version` is not the constant the record
constructors stamp, with `CommitError::Invalid`, and apply nothing. In the in-memory adapter the check stands
after the kill check and after `Transaction::is_valid`, which stays unchanged, and before any guard is judged,
so the transaction's result stays one value. The rest of that entry stands.
