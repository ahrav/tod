# The blob store port reads within a bound, and the trace path reads a manifest and its parts within theirs
Area: Ports

This entry is ticket #313's addition to the blob store port under constraint C5 of the package 1 specification, "the port grows by additions". A change of a port is the decision panel's: it ruled on the sentence below under `ask:c41-blob-read-within-a-bound`, with its clause on the engine's length limit, which the panel asked for.

> `BlobStore` gains the method `fn get_within(&self, compartment: CompartmentId, hash: &ContentHash, bound: u64) -> Result<BoundedBlob, PortError>`, with a default body over `get`, and the type `BoundedBlob` with the three answers `Absent`, `Within(Vec<u8>)` and `Longer(u64)`: for a stored payload of L bytes the in-memory adapter and the file adapter each answer `Within` with the exact bytes at a bound of L and `Longer(L)` at a bound of L - 1, with no byte of the payload copied by the adapter (the file adapter's engine loads no overflow page and copies at most the one page of a payload that lies whole on its row's page); where a length limit of the engine on a connection refuses the statement that reads the length, the file adapter may answer its landed refusal, also where `get` succeeds; and `get` keeps its signature, its sentence and its answers in every implementer, with every caller of `get` keeping its call but the kernel's reads of a stored manifest and of a request's parts.

## The port

`get_within(compartment, hash, bound)` answers `Absent` exactly where `get` answers none, `Within` with the bytes `get` answers where they are at most `bound` bytes, and `Longer` with the stored length where they are more. A bound of 0 answers `Within` for the empty blob alone, and an error is `get`'s error.

The reason for a second read: `get` keeps its signature, its sentence and every caller, so no landed caller, double or suite rule changes, and the kernel's two reads that have a bound move to the new one. The reason for a default body: it calls `get` and judges the returned length, so the simulation's wrapper and the workspace's doubles keep compiling and answer rightly. It copies the payload before it judges, so an adapter that holds payloads owes an override that judges the stored length first; both adapters of the workspace override it, and the suite's rule holds each to its answers. The reason for an answer with the length: a payload over the caller's bound is a fact about the store, and the trace path states the whole sum of a request's parts when that sum differs from the manifest's. A `Refused` port error would lose the length, and a caller could not tell it from the file adapter's `Refused` for bytes that do not match their hash. The type is named `BoundedBlob`, since `Bounded` names a type of the core's record forms and a type of the simulation.

## The two adapters

The in-memory adapter reads the stored payload's length under its lock and clones the bytes only where the length is within the bound.

The file adapter answers from one statement, `SELECT length(data), CASE WHEN length(data) <= ?2 THEN data END FROM blob WHERE hash = ?1;`, 90 bytes, so the length and the bytes come from one snapshot. The reason for one statement: a read of the length and then a `get` reads two snapshots, between which another connection can replace the row. A length over the bound is `Longer` with that length, and the adapter copies no byte of the payload; its hash is not judged, since judging it needs the bytes. Bytes within the bound take `get`'s landed check: they are answered only where their hash equals the key, and a mismatch is `Refused`. Engine errors map as `get`'s do: corruption quarantines the handle at the step `read the payload`, the engine's code 18 is `Refused` with no fault, and every other error is `Unavailable` with no fault. The bound enters the engine as a signed number of 64 bits, clamped at its greatest value, which is above every length the engine holds. For a payload that continues on overflow pages the engine takes `length()` from the record's header and loads no content, and the arm of a `CASE` that is not taken reads no column; for a payload that lies whole on its row's page the engine copies the cell to take its length, at most one page of bytes.

## The trace path

The rebuild of a prompt and the model path's read of an earlier request's manifest read a stored manifest through one function of the kernel, with the bound `MAX_MANIFEST_LEN`. `Longer` is `TraceError::MalformedManifest(ManifestError::TooLong)` with no byte of the blob copied and its hash not judged; `Absent` is `MissingManifest`, and a blob within the bound is decoded as before.

The recording of a request and the rebuild read each part through `get_within` with the bound of what is left: `total_len` less the sum of the parts read ahead of it, and 0 once that sum has passed `total_len`. The prompt's bound of a rebuild is the manifest's stated `total_len`, the one figure a manifest gives for its prompt's size, so a part read within what is left never makes the path copy more than the manifest states. A part within what is left is checked against its hash and joined or counted as before. A longer part is counted by its length, and the path keeps reading behind it, each later part within 0 bytes, because landed cases pin two answers there: the refusal `LengthMismatch` states the whole sum of the parts, and a later part's own refusal (a pointer part, a part of another compartment, a missing part) outranks the length. Ending at the first part that is too long would change both. In the rebuild, the reader that the kernel hands to `Manifest::rebuild` checks the whole sum against `total_len` at the last part, since the core's join sums only the bytes it was handed; `Manifest::rebuild` and `Manifest::join` keep their code, because landed cases of the core call `rebuild` with readers of their own.

## What was weighed

- `get` with a bound as a new argument: it changes every caller and every double of the workspace.
- A method that answers `Result<Option<Vec<u8>>, PortError>` with `Refused` for a longer payload: it loses the length that the trace path states.
- A read of the length and then a `get`: it reads two snapshots.
- A method with no default body: every double of the workspace and the simulation's wrapper would have to implement it.

## The answers that change

Each answer that changes goes from one refusal of the same manifest to another, and no landed case pins one.

- A stored manifest's blob longer than the bound is `TooLong` whatever its content, since its length is judged first. Four answers of the base become `TooLong` there: `NewerFormat` for a blob that opens with a later format number, `Malformed` for one with format 0 or no readable format number, `NotItsHash` for one whose bytes do not match the key, and, over the file adapter, the port's error for one whose row is damaged or over the connection's length limit.
- A part longer than what is left, and a later part read within 0 bytes, are counted and not hashed: where the base answered `PartMismatch` for such a part whose stored bytes do not match their hash, the head answers `LengthMismatch`, unless a later part's own refusal ends the call first. Over the file adapter the same holds for such a part whose row is damaged or over the engine's length limit: the base answered the port's error.

## The sentences this entry narrows

Each landed sentence keeps its bytes; this entry reads it as the second column says.

| Sentence | How this entry reads it |
|---|---|
| The doc of `MAX_MANIFEST_LEN`: "The bound limits the decoder's input and the writer's output; it bounds neither the blob read before the decode nor the rebuilt prompt." | The bound limits the decoder's input, the writer's output and the kernel's read of a manifest's blob; it does not bound the rebuilt prompt. The doc now names the kernel's read. |
| The port's sentence for `get` (#19:157): "Bytes are returned only when their BLAKE3 hash equals the key; a row whose bytes do not match is `Refused`, and the row stays." | It stands for `get`, and for `get_within` where the payload is within the bound. A payload longer than the bound is answered by its length, and its hash is not judged. |
| `docs/decisions/39-a-model-request-is-a-trace-entry-whose-payload-is-a-manifest.md`: "It bounds neither the blob read before the decode nor the rebuilt prompt." | The kernel reads a stored manifest's blob within the bound; the rebuilt prompt is read within the manifest's stated length. That entry keeps its bytes. |
| The same entry: "a reader of the earlier format refuses the new manifests as `NewerFormat` before it weighs their length" | That holds for the decoder, which judges the format first. The kernel's read of a stored manifest judges the blob's length first, so a stored manifest of a later format that is longer than this reader's bound answers `TooLong`. Both refuse it. |
| The same entry: "and then its blob (absent is `MissingPart`, unequal to its hash `PartMismatch`)" | That holds for a part within what is left of the stated length. A longer part is counted by its length and its bytes are not read, so its hash is not judged. |

## The in-memory adapter's allocation case

The lead ruled that the case of the in-memory adapter's copy stands in the landed test target `crates/tod-core/tests/rebuild_reservation.rs`, whose allocator refuses a block above 1 MiB on an armed thread, as one case: a payload of 4 MiB is stored unarmed, and a read within L - 1 under the armed thread answers `Longer(L)`. A build whose read copies the payload asks for a block of 4 MiB under the armed thread; the refusal ends the case's process, which the repository's test runner names by its case. The workspace's files that hold `unsafe` are those the landed entries list: that target's allocator is one of them.

## What stays

1. The rebuilt prompt has no bound of its own. A manifest that states a large `total_len` and names parts of that sum is still read and joined whole; the rebuild's one refusal for size is a failed reservation, `PromptTooLarge`. A bound on a prompt's bytes is set from the runner's measurements of real requests and is later work.
2. The other readers of the port stay on `get`: the model path's reads of a turn's history parts, which have no stated total, the ledger's read of an operation's payload, and every caller outside the kernel.
3. The default body copies before it judges. A wrapper or a double that keeps it answers rightly and holds the payload for a moment. A third adapter that holds payloads and keeps the default body passes the suite and copies whole; no case reaches it, and the override is that adapter's duty. The simulation's wrapper keeps the default body, so the simulation's schedule of port calls stays as it is.
4. The file adapter's engine can still load a row. `get` and the put's probe read a stored payload whole, and the engine loads an oversized cell of an outside writer up to its own limit before the adapter's checks. For a read within a bound the engine copies a payload that lies whole on its row's page, at most one page of bytes.
5. A payload longer than the bound is not hash-checked: `Longer` says how long the stored bytes are, and says nothing on whether they are the key's bytes.
6. The bound is the caller's. The port sets no bound of its own on a payload's size, and `put` admits any length, as before.
7. A cell that is no blob. The statement judges no cell's type. For a null cell, and for a text or integer cell within the bound, the read within a bound answers `Unavailable` at `read the payload` with no fault, where `get` answers `Refused`; for a text or integer cell over the bound it answers `Longer` with the engine's `length()` of the cell, a count of characters for text. The layout's `STRICT` table admits no such cell, and an adopted connection whose authorizer ignores reads of the payload's column, which the crate's text forbids, reads every payload as null. A judgment of the type in the statement comes back when a finding shows such a cell under the layout without a rewrite of the schema, or when a caller acts on the difference between `Longer` and `Refused`.
8. A length limit of the engine on a connection can refuse the statement, as the port's sentence allows: a payload on its row's page that is longer than the connection's length limit, which `get` is refused too, and the statement's own 90 bytes on an adopted connection whose statement length limit is lower, on which `get` still answers. No case pins the second.
9. One line that no case observes: the model path's read of an earlier request's manifest goes through the bounded function. It answers as `get` did for every manifest within the bound. A later part's own refusal behind a part that is too long has no case of the kernel's own; three landed cases of the binary's acceptance target pin it.
