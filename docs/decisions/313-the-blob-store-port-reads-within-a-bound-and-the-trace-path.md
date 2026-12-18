# The blob store port reads within a bound, and the trace path reads a manifest and its parts within theirs
Area: Ports

This entry is ticket #313's addition to the blob store port under constraint C5 of the package 1 specification, "the port grows by additions". A change of a port is the decision panel's: it ruled on the sentence below under `ask:c41-blob-read-within-a-bound`, with its clause on the engine's length limit, which the panel asked for.

> `BlobStore` gains the method `fn get_within(&self, compartment: CompartmentId, hash: &ContentHash, bound: u64) -> Result<BoundedBlob, PortError>`, with a default body over `get`, and the type `BoundedBlob` with the three answers `Absent`, `Within(Vec<u8>)` and `Longer(u64)`: for a stored payload of L bytes the in-memory adapter and the file adapter each answer `Within` with the exact bytes at a bound of L and `Longer(L)` at a bound of L - 1, with no byte of the payload copied by the adapter (the file adapter's engine loads no overflow page and copies at most the one page of a payload that lies whole on its row's page); where a length limit of the engine on a connection refuses the statement that reads the length, the file adapter may answer its landed refusal, also where `get` succeeds; and `get` keeps its signature, its sentence and its answers in every implementer, with every caller of `get` keeping its call but the kernel's reads of a stored manifest and of a request's parts.

## The port

`get_within(compartment, hash, bound)` answers `Absent` exactly where `get` answers none, `Within` with the bytes `get` answers where they are at most `bound` bytes, and `Longer` with the stored length where they are more. A bound of 0 answers `Within` for the empty blob alone, and an error is `get`'s error.

The reason for a second read: `get` keeps its signature, its sentence and every caller, so no landed caller, double or suite rule changes, and the kernel's two reads that have a bound move to the new one. The reason for a default body: it calls `get` and judges the returned length, so the simulation's wrapper and the workspace's doubles keep compiling and answer rightly. It copies the payload before it judges, so an adapter that holds payloads owes an override that judges the stored length first; both adapters of the workspace override it, and the suite's rule holds each to its answers. The reason for an answer with the length: a payload over the caller's bound is a fact about the store, and the trace path states the whole sum of a request's parts when that sum differs from the manifest's. A `Refused` port error would lose the length, and a caller could not tell it from the file adapter's `Refused` for bytes that do not match their hash. The type is named `BoundedBlob`, since `Bounded` names a type of the core's record forms and a type of the simulation.

## The two adapters

The in-memory adapter reads the stored payload's length under its lock and clones the bytes only where the length is within the bound.

The file adapter reads the length and optional payload in one SQLite statement so both come from the same snapshot. It binds only the hash and writes the bound as a decimal integer clamped to `i64::MAX`. The statement uses the built-in `octet_length(data)` for both its result and its `CASE` condition. An adopted connection may supply its own `length`; admission refuses a replacement for `octet_length` that accepts one argument. Checking at admission keeps function lookup off the read path. Otherwise a replacement that overstates the size could withhold a payload that fits, leaving the adapter no bytes from which to recover its size.

For `Longer`, SQLite can read an overflow payload's byte count from its record header. For an on-page payload, each evaluation can copy the cell within SQLite. The adapter copies only a returned blob whose own byte count fits and checks its hash before returning `Within`. Errors use the same mapping as `get`: corruption quarantines the handle, code 18 returns `Refused`, and other read errors return `Unavailable` without a fault.

## The trace path

The rebuild of a prompt and the model path's read of an earlier request's manifest read a stored manifest through one function of the kernel, with the bound `MAX_MANIFEST_LEN`. `Longer` is `TraceError::MalformedManifest(ManifestError::TooLong)`, and the kernel copies no byte of the blob and judges no hash of it (a store that keeps the default body has read the blob through `get` before it answers, as limit 3 states); `Absent` is `MissingManifest`, and a blob within the bound is decoded as before.

The recording of a request and the rebuild read each part through `get_within` with the bound of what is left: `total_len` less the sum of the parts read ahead of it, and 0 once that sum has passed `total_len`. The prompt's bound of a rebuild is the manifest's stated `total_len`, the one figure a manifest gives for its prompt's size, so a part read within what is left never makes the kernel take more bytes of the parts than the manifest states. A part within what is left is checked against its hash and joined or counted as before. A longer part is counted by its length, and the path keeps reading behind it, each later part within 0 bytes, because landed cases pin two answers there: the refusal `LengthMismatch` states the whole sum of the parts, and a later part's own refusal (a pointer part, a part of another compartment, a missing part) outranks the length. Ending at the first part that is too long would change both. In the rebuild, the reader that the kernel hands to `Manifest::rebuild` checks the whole sum against `total_len` at the last part, since the core's join sums only the bytes it was handed; `Manifest::rebuild` and `Manifest::join` keep their code, because landed cases of the core call `rebuild` with readers of their own. A `Longer` answer whose length is within the bound of its read breaks the port's rule, so the kernel takes nothing from it and answers the port error of kind `OutcomeUnknown`, for a stored manifest and for a part, at the recording and at the rebuild. In the rebuild, the prompt buffer and the breakpoint offsets that the join reserved stay held after a part passes what is left, until a later part's refusal or the check at the last part; the later reads within 0 bytes copy no byte of a part.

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

The table quotes each sentence as it stood on the base. This change rewrites the doc of `MAX_MANIFEST_LEN` to name the kernel's read, and every other sentence keeps its bytes; this entry reads each as the second column says.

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
4. `get` and the put's probe read a stored payload whole. For a bounded read SQLite can copy a payload that fits on its row's page once per evaluation of `octet_length(data)`, at most one page per evaluation.
5. A payload longer than the bound is not hash-checked: `Longer` says how long the stored bytes are, and says nothing on whether they are the key's bytes.
6. The bound is the caller's. The port sets no bound of its own on a payload's size, and `put` admits any length, as before.
7. The layout's `STRICT` table requires a non-null blob. Outside that layout, a null cell or a text or integer cell within the bound returns `Unavailable` without a fault, where `get` returns `Refused`. An over-bound text or integer cell returns `Longer` with the engine's byte count.
8. SQLite can refuse an on-page payload over its length limit or a statement over its SQL text limit. The bound's decimal digits affect statement length. A connection can therefore admit `get` and refuse `get_within`. Both reads bind one variable, so a variable limit of one suffices for either.
9. The model path reads an earlier request's manifest through the same bounded function. Its regression case uses a later-format manifest one byte past the bound: the bounded read returns `TooLong`, while an unbounded read followed by decoding returns `NewerFormat`.
