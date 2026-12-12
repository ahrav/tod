# A stored body is a tag and the record's struct
Area: Stored form

`crates/tod-core/src/records/form.rs` defines the bytes of every record, with its cases under `records::form::`.
`encode(&Record)` gives the varint of the record's `schema_version`, the tag, followed by the `postcard` encoding
of the record's struct, and `decode(RecordKind, &[u8])` reads it back. The form level is `SchemaVersion::INITIAL`,
the version every record constructor stamps; it is 1 and serves all eleven kinds, and the form adds no second
constant. `encode` refuses a record whose `schema_version` is not the level with `FormError::NotCurrent`, and a
record whose body would pass `MAX_BODY_LEN` with `FormError::TooLarge`. A put whose record `encode` refuses, for
either cause, is `Invalid` on every adapter of the record store: the specification's commit order names that one
cause, "a put whose record `encode` refuses", which holds both, so `Invalid` still gains the one cause its C5
names. In this change no adapter calls `encode` yet: the in-memory adapter and the conformance suite of the record
store stay as they are. The SQLite adapter's unit wires `encode` into its puts; the unit of the indexed reads,
which adds the off-level rule to the suite and changes the one suite helper that raises a record's version, adds
the in-memory refusal through `encode` and a suite rule that a record whose body is `MAX_BODY_LEN` bytes lands and
a transaction holding one a byte longer is `Invalid` and applies none of its puts, on both adapters.

`decode` refuses, in this order: bytes that end inside the tag (`Truncated`) or a tag varint longer than a `u64`
(`Malformed`); a tag of 0 (`ZeroTag`); a tag above the level, with `NotCanonical` where its varint carries a
needless byte, which no writer gives, and otherwise with `NewerThanReader` and the kind and both versions, since a
read followed by a put would drop the fields of the newer level; bytes longer than `MAX_BODY_LEN` (`TooLarge`), so
a newer body is named as newer whatever its length; then, while reading the struct, a cut body (`Truncated`), a
field whose bytes break the wire format (`Malformed`) and a field value its type refuses (`InvalidValue`); a
trailing byte (`TrailingBytes`); and last, for a body that decoded whole, a valid `schema_version` other than its
tag (`TagMismatch`), and then a body other than the record's own (`NotCanonical`). A body
`schema_version` of 0 is a value `SchemaVersion` refuses, so it gives `InvalidValue` while the struct is read and
never reaches the tag comparison. A lower tag will select a frozen copy of that level's shape and fill each later
field with its default; level 1 has no lower level, so no such copy exists yet. At level 1 every accepted body
yields a record at the current level. `FormError` is `#[non_exhaustive]`.

`decode` refuses a body that is not the one `encode` gives for the record it decodes to (`NotCanonical`). The
wire format reads a varint with a needless byte and a set out of order or with a repeated member, and each of these
decodes to a record whose own body differs from the stored one. Refusing them keeps one body for each record of a
kind at a level, so within one kind and level the stored bytes are a function of the value alone in both
directions; the check costs one encode for each decode. A body holds no kind code: the kind comes from the store's
row, bytes written for one kind may decode as another, and a successful decode does not establish the kind, so a
store compares the decoded record's key with its row's key. A body of a lower level, once one exists, is compared
with the encoding of its frozen value at its own level, before the value is filled up to the current shape.
A field whose bytes break the wire format (a varint longer than its type, an option or `bool` byte above 1, text
outside UTF-8) gives `Malformed`, and a value its type refuses, a variant past an enum's last among them, gives
`InvalidValue`.
