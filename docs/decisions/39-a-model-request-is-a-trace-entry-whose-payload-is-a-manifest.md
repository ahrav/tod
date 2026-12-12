# A model request is a trace entry whose payload is a manifest blob
Area: Kernel verbs

Decision 8 of the package 1 specification. A model request is a `TraceEntry` of kind `request` whose
`payload_ref` is `PayloadRef::Stored` with the hash of a manifest blob in the entry's compartment. No record field
changes: the nine sealed records already hold what a request needs (the task, the run, the kind label, the
versions, the payload reference, the cost and the place), and a manifest is a payload like any other. The core
names no provider. `crates/tod-core/src/trace.rs` holds the manifest, `TraceContext` (the values every entry
takes from its caller, with a constructor that leaves both versions unset), `TracePayload` (bytes or a pointer),
`Prompt`, `TraceError` and `TraceLabel` with the three labels this unit names, `request`, `output` and
`checkpoint`. Breakpoints are counts of parts; the adapter that speaks to a provider maps a count to that
provider's own marker.

- **The manifest's fields**, in this order: `parts`, the `EvidenceRef` of each part of the whole prompt in order;
  `breakpoints`, each a count of parts after which a cached prefix ends, strictly rising from at least 1 to at
  most the count of parts; `total_len`, the prompt's length in bytes; `prompt_hash`, the BLAKE3 hash of the whole
  prompt. Its bytes are the varint of its own format number, `MANIFEST_FORMAT` (1), then the `postcard` encoding of
  the four fields. The format number is the manifest's own, apart from the records' form level: a later format
  reads every earlier one, and a format above the binary's is refused as `ManifestError::NewerFormat`, carried by
  the malformed-manifest refusal. The number covers the bytes and the accepted values of the four fields and of
  the types they embed (`EvidenceRef`, the minted ids, `ContentHash`): a change to any of them raises it in the
  same commit, and the reader keeps a decoder for each earlier format, which it selects by the format number. A
  format of 0, bytes with no readable format number, a cut or trailing byte and a field that breaks the wire format
  are `Malformed`; a well-formed body then goes through the constructor, whose `BreakpointsNotRising` and
  `BreakpointPastParts` a decode returns unchanged.
- **The manifest's size.** With at most four breakpoints, `Manifest::to_bytes` writes at most 160 bytes plus 34
  for each part: an event or trace part is 17 bytes and a blob part 33. That is a property of the writer:
  `from_bytes` also reads longer, non-canonical varints of the same fields, each list's count as `postcard` reads a
  `usize`, so up to ten bytes on the 64-bit targets the workspace builds. Both stop at `MAX_MANIFEST_LEN`, 1 MiB
  with the format number, room for about 30,000 parts and the figure of a record body's `MAX_BODY_LEN`: `to_bytes` and so
  `record_model_request` refuse a longer manifest before any read or write, the writer stopping at the first byte
  past the bound through the record codec's bounded output, and `from_bytes` refuses longer bytes after the format
  checks and before it decodes a field, as `ManifestError::TooLong`. The bound limits the decoder's input bytes,
  and so the members one decode builds, at most one per input byte: an estimate of the heap that takes is 8 MiB
  for a list of one-byte breakpoints and 2 MiB for a list of event parts, and the code enforces no heap ceiling.
  It bounds neither the blob read before the decode nor the rebuilt prompt. It never falls, so every manifest
  written under it stays readable. A raise changes the manifests a format accepts, so it raises `MANIFEST_FORMAT`
  in the same commit, and a reader of the earlier format refuses the new manifests as `NewerFormat` before it
  weighs their length.
- **A session's cost.** Recording reads, and the manifests list, the sum of each request's part count. Where each
  request lists a retained prefix that grows by a bounded number of parts a turn, that sum grows with the square
  of the session's requests, within the manifest's bound; a request over a window of fixed size costs the same
  each turn, and equal manifests are one blob. A manifest that names an earlier one as its prefix is the later
  remedy, and a measured session on the on-disk adapters is what would bring it in.
- **What `record_model_request` takes.** A `TraceContext` and a `Manifest` built by `Manifest::new`, so
  breakpoints that do not rise or pass the parts are refused as `ManifestError` before the method runs, and the
  method checks the content: the length against the parts at recording, the whole hash at each rebuild. The
  manifest's counts and `total_len` are `u64` under "The rules that keep stored bytes stable"; a part's index in
  `TraceError` is `usize`, since an error value is never stored.
- **The prompt is its parts' bytes in order.** A part's bytes are the payload of what its reference names: an
  event's `payload_hash` blob, a trace entry's `payload_ref` blob (for a request entry, its manifest bytes), or
  the blob itself. Bytes between parts, such as role markers or separators, are blob parts. Recording a model
  request writes its manifest and no concatenated prompt, and a rebuild writes nothing. The same bytes can still
  stand in a store as a part, or as an unrelated payload that `record_trace` was given; a prompt of one non-empty
  part is that part's blob.
- **A trace entry is written once.** `record_trace` commits the entry under `Expect::Absent` and no method
  changes it later.
- **Recording is a host-side write with no fence**, blob first and record second: `record_trace` puts the bytes in
  the blob store of the entry's compartment, or keeps a pointer as `PayloadRef::Fetchable` with its locator and
  hash as given, then mints the id from the `Clock` and `Entropy` ports, takes `created_at` from
  `RecordStore::now` and commits the entry. A kill between the two leaves an unreferenced blob, never an entry
  that names a missing blob. `record_trace` reads no task record: the caller is the host, which knows the task's
  scope and compartment and supplies them together. An id that cannot be minted is `TraceError::IdUnavailable`. A
  refused commit is `TraceError::Port`: `Conflict`, `Fenced` and `Invalid` leave every record unchanged and are a
  `PortError` of kind `Refused` whose detail names the result; `Unavailable`, and any result the record store adds
  later, is kind `OutcomeUnknown`, since the store documents it as possibly a lost answer to a commit that
  applied, and `PortErrorKind::Unavailable` promises a call that took no effect. That mapping replaces the
  ticket's `Unavailable` by the lead's ruling on the decision panel's `ask:trace-commit-kind`. Every other port
  failure (a read, the blob put, the store clock) is `TraceError::Port` with the adapter's error unchanged, so an
  `OutcomeUnknown` from a recording method can come from a failed read or put that submitted no entry; the kind
  alone does not say that a commit was tried.
- **What recording checks.** `record_model_request` encodes the manifest within its bound and reads every part
  before it writes anything: the part's record exists in the entry's compartment, its blob is there and its bytes
  equal their hash; a part that names a pointer entry is refused; the parts' summed length must equal
  `total_len`, summed so that no overflow can make it equal. Then it records the manifest's bytes with the label
  `request`. It trusts the stated `prompt_hash`, which every rebuild proves, so a wrong hash is recorded and its
  rebuild is refused. A request refused by these checks puts no blob and commits no record. A request refused
  after them (an id that cannot be minted, the store's clock, the commit) can leave its manifest blob, as
  `record_trace` can leave its payload, and a commit refused as `OutcomeUnknown` may have applied its entry.
- **A rebuild reads one compartment.** `rebuild_prompt` reads, in order: the trace entry (absent is
  `UnknownTrace`; another kind or a pointer payload is `NotARequest`); the manifest blob in the entry's compartment
  (absent is `MissingManifest`; bytes unequal to their hash, longer than the bound or that do not decode are
  `MalformedManifest`); each part in order, its record (absent is `MissingPart`, a record of another compartment
  `ForeignPart`, a pointer entry `PointerPart`) and then its blob (absent is `MissingPart`, unequal to its hash
  `PartMismatch`), each with the part's index from 0 in the whole prompt; last the length and the whole hash
  (`LengthMismatch`, `PromptHashMismatch`). Past `total_len` it reads and sums the remaining parts, so a later
  part's refusal still comes first and the length refusal states the whole sum, and it holds no more of their
  bytes. It hashes each part as it joins them within `total_len`, so the whole hash is judged whether or not the
  bytes are held. It reserves nothing before the first read. It keeps the reader's buffer of the first nonempty
  part as the prompt's and then reserves, fallibly, room for every breakpoint's offset, writing offset zero for
  each breakpoint ahead of that part, and then room beside the part for exactly the rest of `total_len`, so the
  offsets are live while the buffer grows and a growth that cannot fit beside them is refused; where every part is
  empty it reserves the offsets' room after the last read. So no request for the prompt's bytes or its offsets
  comes before that part's read, the reader's copy of that part needs room for itself alone, and a prompt that
  one part fills needs one copy of it, not two; an append within that room grows nothing, so a prompt of a size
  the allocator grants is never refused by a doubling of the room past it. The reader's own copy of each part
  stays infallible. A reservation that fails releases the bytes in the same way, and a
  rebuild whose parts, length and whole hash all pass then refuses as `TraceError::PromptTooLarge`, an appended
  variant; a wrong hash is `PromptHashMismatch` whether or not the bytes could be held. Recording holds one part
  at a time and applies no such limit, so a small manifest that repeats a large blob records and its rebuild can
  be refused so; the refusal replaces an abort of the process and detects only a failed reservation. The
  rebuild refuses a failed reservation where it asks for one, and it promises no such refusal for any other
  allocation, the reader's copy of a part among them, which can still abort the process. The bound on a
  prompt's bytes, and with it that promise, belongs to the runner's package. No bound on
  a prompt's bytes stands in this increment: the bound is set from the runner's measurements of real requests,
  in the runner's package, and decision 8 of the specification stays as published until then. The rebuild
  returns the bytes and the byte offset of each breakpoint only when every check passed. Recording and
  rebuilding share one read of a part, so both see only the entry's compartment. The checks prove the references
  consistent inside that compartment and authorize no reader: the host decides who reads a prompt, and the
  gate's read check in front of a rebuild is a later unit's.
- **The reservation test binary holds unsafe code of its own.** `crates/tod-core/tests/rebuild_reservation.rs`
  installs a global allocator, an `unsafe impl GlobalAlloc` that forwards to the system allocator and returns
  null, the refusal its contract allows, for a request above a ceiling while a test arms it, or past a per-thread
  byte budget. An integration test compiles as a crate of its own, so it stands outside the library's
  `#![forbid(unsafe_code)]`, which still covers every line of `tod-core` itself; no other file of the workspace
  holds `unsafe`. The allocator is how a test makes a reservation fail without exhausting the host's memory. The
  binary pins the refusal after every part read and the hash's precedence over it; that the offsets' reservation
  alone refuses; that reads after the release keep each part's index and reference and end at a part's error; the
  exact reservation; under the byte budget, that a prompt one part fills rebuilds in room for one copy of it;
  and that the offsets' room is reserved after the reader's copy of the first nonempty part, so a budget that
  holds that copy and too little room beside it for the offsets refuses as `PromptTooLarge`; and that the offsets
  are reserved before the buffer grows, so where two parts fill the prompt and the budget holds the growth but not
  the offsets beside it, the growth is refused, the reader's copy of the second part fits in the room the release
  frees, and the rebuild refuses as `PromptTooLarge`.
  Each manifest refused as `PromptTooLarge` has a twin, the same manifest unarmed or less one part and its
  breakpoint, that rebuilds, so the binary shows the refusal comes from the failed reservation and from no fixed size. It shows no
  bound on a prompt's bytes, and none stands until the runner's package measures real requests and sets it.
- **What the checks prove.** `PartMismatch` and `MalformedManifest(NotItsHash)` judge the bytes the blob port
  returns. A blob adapter that checks a blob's hash itself and refuses the read gives `TraceError::Port` with no
  part index; matching that refusal to the trace's own refusals belongs to the unit that wires the on-disk
  adapters. The length and the whole hash prove the prompt's bytes and not the boundaries between its parts, so a
  breakpoint's offset rests on an event's `payload_hash` and compartment, and a trace entry's `payload_ref` and
  compartment, staying as they were committed, and a rebuild trusts its own request entry the same way. No kernel
  verb rewrites them; the record store's contract still lets a versioned put replace a record of any kind, so a
  rule that makes trace entries, and an event's payload and place, written once at the store is a later port
  change. `rebuild_prompt`'s rustdoc states the precondition.
- **`record_trace` writes any kind label.** The host records outputs, checkpoints of its own and other labels
  through it; a `request` entry written that way skips the recording checks, and its rebuild still checks every
  part, the length and the whole hash, so no unchecked prompt is returned. `record_model_request` is the one
  method that checks a request before it is recorded.
- **A retry after `OutcomeUnknown` reads first.** A host that records again mints a new id, so a retry after a
  commit that applied leaves a second entry of the same payload and the same cost; each entry is still whole and
  written once. A caller that retries after `OutcomeUnknown` reads the record store first, and the read settles
  nothing: the refusal carries no id, so the only read is a scan matched by content; a match names no attempt,
  since equal entries can legitimately repeat within a run, and a miss does not prove the commit never lands.
  Whether a trace entry's id should be a function of its content, or held by the caller, so a retry lands on the
  same key, is left open for a later ticket.
- **Kernel shape.** The three methods stand in `crates/tod-kernel/src/trace/mod.rs`, beside the fifteen verbs and
  outside the verb modules. `KernelError` gains one appended variant, `Trace(TraceError)`. The step's checkpoint is
  no trace method: it is one more put of the fenced step commit.
- **The acceptance case's dependencies.** The package `tod` gains `tod-core` and `tod-kernel` as
  dev-dependencies, for `crates/tod/tests/acceptance.rs` alone: the case needs the core's records and manifest
  and the kernel's three methods. Both are path crates of this workspace, so no external package enters the lock
  file, and no build of the `tod` binary outside its tests compiles them. The case's schedule forces the
  separator blob onto two turns before the last, so on every seed it stands twice with a part before it and a
  part after it, and the case asserts both occurrences so.
