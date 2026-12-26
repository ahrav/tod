# A bounded read refuses a row whose cell is no blob
Area: Local blob store

This succeeds limit 7 of `313-the-blob-store-port-reads-within-a-bound-and-the-trace-path.md`. One sentence of that limit
is replaced: "Outside that layout, a null cell or a text or integer cell within the bound returns `Unavailable` without a
fault, where `get` returns `Refused`." The rest of it stands. The layout's `STRICT` table requires a blob that is not null,
so such a cell takes damage to the file or an edit from outside. A text or integer cell over the bound returns `Longer`
with the engine's byte count.

- **What the read answers.** `FsBlobStore::get_within` returns `Refused` without a fault for an existing row whose cell is
  null, at every bound, 0 among them. It returns the same for a text, integer or real cell of at most `bound` bytes by the
  engine's count. Text that holds the key's bytes is refused too. Kind and detail are those of `get` for the same row, so
  the sentence of file 313 that an error of `get_within` "is `get`'s error" now holds for these cells. `Absent` is the
  answer for a key with no row, and for nothing else.
- **Why.** Since ticket #242 the kernel's provider path reads the kind of that error. A relayed call leaves out of its
  batch the parts that the run's last body shares, and it puts a part again where its read-back is refused. `Unavailable`
  says that a read failed over a row that may be sound, so there the path refuses the call and makes no second put of the
  part. The call's batch, with its manifest and any new part, was put ahead of the read and can stand as blobs that no
  entry names. A put repairs a row whose cell is no blob, and `get` already refused such a row. With `Unavailable` from
  the bounded read, one such row refused each call of the run that shared the part, where a put of every part had repaired
  it and answered.
- **How.** The adapter reads the byte count as an optional number and hands the hash check no data for such a cell. The
  check then gives the refusal that `get` gives.
- **What was weighed.** The kernel could also have put a part again behind `Unavailable`. A busy or failed read would then
  be followed by a put, and the case `a_shared_part_whose_read_fails_refuses_the_call_ahead_of_its_send` holds that it is
  not.
- **Who else sees the kind.** The trace path passes the port's error on at the recording of a request, at the rebuild of a
  prompt and at the read of an earlier request's manifest, so each shows `Refused` for such a row. Each refused it before
  too. The intake's check for a lost payload and the read of a stored tool call's command turn every error of the read into
  `KernelError::Unavailable`, as before.

What this does not claim:

1. Not every damaged database can be repaired by a put. Damage that the engine reports as corruption still returns
   `Unavailable` and quarantines the handle, and so does a put over a row that the hash index names wrongly.
2. A failed read answers as before. A busy read is `Unavailable`, and so is a payload read that the engine fails, except
   by code 18, the engine's length limit. That one is `Refused`, as file 313 says, and a sound row can give it on a
   connection with a lowered limit. The provider path then puts the part once and reads it again, where the call left that
   part out of its batch.
3. The case over the local store in `crates/tod/tests/provider_store.rs` plants a null and a text cell between two calls
   of one run. The integer cell, the real cell and the text with the key's bytes are planted in the adapter's case alone.
