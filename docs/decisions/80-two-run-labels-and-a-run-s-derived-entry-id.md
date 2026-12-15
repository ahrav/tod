# Two run labels and a run's derived entry id
Area: Kernel verbs

This entry adds to "A model request is a trace entry whose payload is a manifest blob" (the file
`39-a-model-request-is-a-trace-entry-whose-payload-is-a-manifest.md`), which names the three labels `request`,
`output` and `checkpoint` and leaves open whether an entry's id is derived.

- **Two labels.** `TraceLabel` gains `Input`, the bytes a run appended for one model turn, and `Fault`, a turn's
  fault, whose payload is the class's fixed name. `as_str` gives `input` and `fault`. `TraceKind` is an open
  label, so no stored form changes: an entry of either kind was storable before, and the labels name what the
  model path writes.
- **The derived id.** `tod_core::trace::run_entry_id(run, label, position)` is `TraceId::mint(t, draw)`. `t` is
  the run id's time part, its bytes 0 to 5 as big-endian milliseconds. `draw` is the first 16 bytes, as a
  big-endian number, of the BLAKE3 digest of the version byte `01` and then each field as its length in 8
  little-endian bytes and its bytes, the framing of the operation id and of an alert's id: the label's text, the
  run id's 16 bytes and the position in 8 little-endian bytes. `mint` keeps the draw's low 80 bits, so the id's
  bytes 0 to 5 are the run id's and its bytes 6 to 15 the digest's. Positions count from 0, and a turn's entries
  share its position. The checkpoint stands at position 0.
- **Why derived.** A minted id comes from a worker's clock and entropy, so a second kernel handle cannot find the
  entries of a run it did not write. A derived id lets any handle find a run's checkpoint, each turn's input and
  each turn's output by key reads, and lets the store's commit under absent order two handles that take one
  position. The entries keep their minted neighbours' form: a derived id is a valid `TraceId` that sorts by the
  run's time.
- **Known answers.** For the run `RunId::mint(Timestamp::from_millis(1_700_000_000_000), 0x0102030405060708090a)`,
  whose bytes are `018bcfe568000102030405060708090a`, the crate gives the six ids the ticket states:
  `checkpoint` at 0 `018bcfe5680046b46430034cdd5e5252`; `input` at 0 `018bcfe56800f5fcfeeda7cb7be987bd`;
  `request` at 0 `018bcfe56800c779fe0833af83bbe860`; `output` at 0 `018bcfe56800afa0ab7c393803ea33a2`; `fault` at 0
  `018bcfe568007d8eb92cc24b644f455d`; `input` at 1 `018bcfe5680023faa6142f7ce5b522de`. The test file
  `crates/tod-core/tests/run_entry_id.rs` pins them and shows that each input changed alone changes the id, so the
  test module of `trace.rs` gains one test alone, the pairs of the two labels.
