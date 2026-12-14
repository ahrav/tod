# The fixed event mix, version 1
Area: Measures

The module `mix` of the library target of the package `tod` defines the fixed event mix once, as decision 10 of
the records-and-store specification states it, in wrapping 64-bit integer arithmetic, shifts, xor and
remainder, so every host derives the same events and payload bytes for a seed. The mix is a fixed load for two
measures, `bytes_per_event` and `hot_bytes`; it is not a state a kernel produces, since its events name tasks and
subjects that have no record.

| Parameter | Value | Evidence |
|---|---|---|
| Events | 100,000, one payload each | `hot_bytes`'s budget of 409,600,000 is 100,000 events of the build plan's 4,096 bytes |
| Distinct payloads | 75,000; exactly 25,000 events repeat an earlier payload of their own compartment | an estimate of the repeat share (the specification's OQ3), large enough that the store-once rule moves the reading |
| Lengths | each of the 250 entries of `SIZE_TABLE` is the length of 300 distinct payloads; the table sums to 1,024,000, so the distinct payloads sum to 307,200,000 bytes, a mean of 4,096 | the build plan's budget per event as the mean, an estimate (OQ3); the entries run from 28 to 88,383 with a median of 1,572, in steps that grow from 22 bytes near the middle to factors of about 1.7 at both ends, and 188 of the 250 lie at or below 4,096, so short and long payloads both occur |
| Compartments, sources | 4 compartments, 2 sources each | each compartment is one file of the blob store, and each source a cursor and a pending-source index key of the record store |
| Tasks, subjects, kinds | 500 tasks (task `t` in compartment `t % 4`), 2,000 subjects, 8 kind labels | the task count groups the pending-event index entries by task, 200 events to a task on average, and the 8 sources group them by source, 12,500 to a source; delivery and correlation keys stay one per event; subjects and kind labels vary the stored event bodies |
| Correlation | one event in eight, by draw | fills the record store's correlation index |
| Payload text | an index line, then lines of one of 255 topics, each line one of the topic's 511 shapes of 3 to 12 tokens over 4,095 seeded words, with skewed draws | text with repeated words, as real deliveries carry; nothing is compressed in this increment, so no reading depends on the content |

The streams, the shuffle of the lengths, the repeat rule and the payload text are the specification's decision 10
word for word; `crates/tod/src/mix.rs` is their one implementation. The test `mix::events_and_first_payloads_hash_to_the_pinned_digest`
pins a BLAKE3 digest of `events(0)` and its first 256 payloads, 7,254,474 input bytes, which a reference
generator written apart from this code gave, with a BLAKE3 of its own checked against the 35 official test
vectors; the layer-by-layer vectors of streams, the skew function, words, payloads and events stand in
`mix::vectors_hold_layer_by_layer`.

The event lists of five more seeds (1, 2, 3, 4294967296 and 18446744073709551615) are pinned in
`mix::events_of_five_more_seeds_fold_to_the_second_generators_values`: for each, the byte length of the 100,000
text lines of the digest's form, their 64-bit FNV-1a fold, the last line and the event that makes the last
distinct payload. The values come from a second generator of the event list, written from decision 10's text
apart from this code during the probe of this ticket; it gives the same 100,000 lines as this code for seed 0
and for each of the five. Seeds 1 and 4294967296 make their last distinct payload at event 99,998, so their last
event is a repeat taken without the repeat draw, the branch of the rule that seed 0 never reaches.

The record values of the mix: the clock starts at 1,800,000,000,000 milliseconds and event `i` is built, and
created, at the start plus `i`. Source `s` is the text `mix-source-<s>`, kind `k` the label `mix.kind.<k>`, and the
delivery key the 36-character key of the event's attribute stream. The `n`th id mint takes two draws of
`Stream(seed, 0x6964, n)`, the first as the high 64 bits: the four scopes (`n` 0 to 3), one bounding each
compartment, whose `CompartmentId` is derived from it; the 500 tasks (`n` 4 to 503); the 2,000 subjects (`n` 504
to 2,503); all at the start; then for event `i`, at its own time, its `EventId` (`n` = 2,504 + 2 `i`) and, where it
carries one, its `CorrelationId` (`n` = 2,505 + 2 `i`). An event holds its compartment's scope and compartment,
its one subject, its kind label, its delivery id, the hash its put returned, the status `Pending`, its task's id
and its correlation id where it carries one. Each source has one cursor with its compartment's scope and
compartment, the start position, a staleness bound of 60,000 milliseconds and as `created_at` the time of the
first event of the chunk that first puts it; the first chunk that names a source puts the cursor under
`Absent`, and each later chunk puts the same cursor under its stored version.

A change of the mix, its parameters or its record values moves every later reading, so it is a new entry here
that names this one.
