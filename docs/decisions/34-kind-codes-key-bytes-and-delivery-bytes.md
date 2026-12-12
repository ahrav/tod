# Kind codes, key bytes and delivery bytes
Area: Stored form

`RecordKind::code` gives the kinds the codes 1 to 11 in the order `Scope`, `Event`, `Task`, `Wait`, `Operation`,
`TraceEntry`, `Subject`, `Link`, `Claim`, `SourceCursor`, `Note`, from an explicit table, never from declaration
order. A kind code is stored data in every row's key: a code never changes and is never reused, and a new kind
takes the next unused code by an explicit entry of the table. `Key::to_bytes` gives the identity's raw bytes, 16
for a minted id, most significant byte first, 32 for an operation id and the text's bytes for a source, and
`Key::from_bytes(kind, bytes)` reads them back, refusing bytes that are no key of that kind with `NotAKey`. Within
one kind the bytewise order of key bytes equals the order of `Key`, since both adapters return `scan` in that
order; a length prefix would sort the source `b` before `aa`. `DeliveryId::to_bytes` gives the delivery's stored
form at level 1, the source's text and then the key's text, each after its length as a varint; the delivery column
holds these bytes, and no later level changes them.
