# The record store refuses a body past `MAX_BODY_LEN` on both adapters
Area: SQLite record store

By the lead's ruling of 2026-12-10 this entry replaces the assignment in "A stored body is a tag and the record's
struct" of the in-memory refusal and its suite rule to the unit of the indexed reads: the unit of SQLite
transactions adds both. The in-memory adapter refuses, as `Invalid`, a transaction that holds a put whose
record `encode` refuses, which covers a body longer than `MAX_BODY_LEN` beside the schema version it already
refused; the check stands after `Transaction::is_valid` and before any guard is judged, so
the transaction's result stays one value. The SQLite adapter refuses the same transaction in its step 1. The
second suite function gains one rule, which both adapters pass: a note whose body is exactly `MAX_BODY_LEN`
bytes lands and reads back whole, and a transaction that holds a note one byte longer, before or after a fresh
task, is `Invalid` and applies none of its puts, also where the same transaction holds a failing check, a failing
fence or a stale put, and also as a matching update of the held note; a stopped handle answers the same
transaction `Unavailable`. The suite builds the note's length exactly: subjects fill all
but the last 140 bytes or a little more, and one cursor key, whose length varint takes two bytes, fills the rest.
Four fault controls in the port's test module fail the rule: a store that refuses a body at the bound, one
that applies the other puts of a transaction with an oversized body, one that judges the guards before the
size, and one that checks the size of inserts alone. The record store's suite holds
twenty-seven rules: the twelve of `conformance`, the twelve of `conformance_indexed` and the three of the core's
case. This replaces the count of twenty-six in "The record store's contract with indexed reads".
