# Constrained types decode through their checks
Area: Stored form

No refused value is built by a decode. Each constrained type decodes through a public validating conversion by
`#[serde(try_from = ..)]` above the type: the five labels and the ten bounded texts from a `String`, refused with
their `TextError`; `SchemaVersion` and `GoalVersion` from a `u64`, refused below their start with `CounterError`
(`FencingToken` shares the definition and accepts every value); and `PortError` from its kind and detail. The
labels', the texts' and the counters' conversions accept exactly what their type's `new` accepts. `PortError`'s
keeps a detail of up to `PortError::MAX_DETAIL_LEN` bytes, the empty detail and one at the bound among them, as
stored, and refuses a longer one with `port_error::DetailTooLong` where `PortError::new` cuts it, so a stored detail
is read back whole or not at all. `decode` reports each refusal as `InvalidValue`. `DeliveryId` decodes through its
two bounded texts: its own constructor checks nothing beyond them. A stored `Position` of 0 decodes as
`Position::START`, as "Position zero is reserved for the start cursor" has it, so a position has no invalid stored
value; a minted id, a hash and an operation id are any bytes of their length.

The stored types' `serde` impls serve the stored form. `PortError` reads the shape it writes: it writes a struct
of its two fields and reads from a private struct of the same name, fields and field order, which the conversion
then checks; `postcard` gives the two shapes one byte sequence, and a test reads a `PortError` and a
`SourceCursor` that holds one back through `serde_json`, which tells a struct from a tuple. A label, a bounded
text and a counter write a newtype struct and read their inner value, so they read back in a format whose newtype
structs are transparent, `postcard` and `serde_json` among them, which a test pins for one of each; a format that
tells a newtype struct from its inner value reads none of them back. Every decode bounds its input by
`MAX_BODY_LEN`; a caller that runs a stored type's `Deserialize` on other input bounds that input itself.

The `serde` derive is an attribute line of its own, `#[derive(serde::Serialize, serde::Deserialize)]`, first among
a stored type's attributes, above its doc comment, with its `#[serde(try_from = ..)]` line, where it has one,
directly below it. On each of the nine sealed structs the unchanged line `#[derive(Debug, Clone, PartialEq, Eq)]`
stays directly above the struct line that the records' seal reads; the two auxiliary records and the other stored
types take the same layout. `rustfmt` merges two adjacent derive lines into one, and the doc comment between them
keeps them apart under its default settings, so the workspace's formatting gate stays as it is. The derives name
their full paths, so `port_error.rs` gains no `use` line. Every stored type takes the derive except the eleven
minted ids, whose `serde` impls are written by hand to give their 16 bytes; `CompartmentId`, `OperationId` and
`ContentHash` take the derive. The minted ids and `OperationId` gain `from_bytes`, a constructor from their bytes
visible in the crate alone.
