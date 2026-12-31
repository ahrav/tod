# Decode compares a stored body with its encoding as the encoding runs
Area: Stored form

`decode` refuses a body that is not the one its record writes. "A stored body is a tag and the record's struct"
(`34-a-stored-body-is-a-tag-and-the-record-s-struct.md`) sets that check and gives its cost: "the check costs one
encode for each decode". Both stand. Before this entry the encode wrote the whole body into a second buffer, and the
two were compared at its end. It now writes into no buffer (#710). `Unmatched` in `crates/tod-core/src/records/form.rs`
is a `postcard` output that holds the bytes of the body still to match. It takes each piece of the encoding off their
front, and it fails at the first piece that differs from them or runs past their end. At the end of the encoding it
fails where bytes are left.

## What the check proves

The body equals the encoding, under the body's own tag, of the value that was read from it, in each byte and in length.
So within one kind and level the stored bytes are a function of the value alone, and the value of the bytes. A body that
a frozen copy reads is compared with the encoding of its frozen value at its own level: `frozen` in `form/level_1.rs`
takes the same output.

## The answers stay, in their order

- `TagMismatch` where the record's own `schema_version` differs from the tag. `body` and `frozen` compare the two ahead
  of the encoding's first byte, so a difference in the bytes hides none.
- `NotCanonical` where the encoding differs from the body, is longer or is shorter.

## Why every failure of the check is `NotCanonical`

`postcard` 1.2.0 hands on no error of an output. It makes each one `SerializeBufferFull`, or `CollectStrError` where
`collect_str` writes its text. `body` words the first `TooLarge`, which is right for a writer under a bound and wrong
for a comparison.
So `decode` answers `NotCanonical` for every failure but `NotCurrent`, which is the tag's. Two failures of another kind
would read the same, and neither occurs:

- **An encoding over `MAX_BODY_LEN`.** At the kind's level its answer before this entry was `TooLarge`. The check runs on
  a body of at most that length, and no value encodes to more bytes than it was read from: the encoder writes the
  shortest varint, a set holds no more members than its stored list, and a stored type's conversion keeps the value that
  it accepts.
- **A failure of the record's own encoder.** The record types derive `Serialize`, and a minted id, whose impl is written
  by hand, writes an array of 16 bytes. None returns an error of its own, so no case observes this arm. A change that
  adds a field whose encoder can fail takes up this rule again.

## What changes elsewhere

`encode` and its bounded output keep their form for every writer. No stored byte, level, key or refusal changes.

"A body is at most 1 MiB" (`34-a-body-is-at-most-1-mib.md`) counts the second buffer in the memory of one decode: "and
the canonical check then re-encodes a body of up to 1 MiB, so the peak stands some MiB above that figure". The check now
adds no buffer to that peak. The list's old and new buffers, which stand together while it grows, still do.
