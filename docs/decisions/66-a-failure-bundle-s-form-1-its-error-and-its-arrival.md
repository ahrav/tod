# A failure bundle's form 1, its error and its arrival
Area: Ports

`crates/tod-core/src/ports/failure_bundles.rs` gives the provisional `FailureBundle` stable bytes and one way to
become an arrival, so a later reader of bundles reaches the form in the core without the spool crate. The
provisional port gains items and none is redefined: `FailureBundle::new` and `BundleKey::new` keep their
signatures, the `FailureBundles` trait and its suite stay as they are, and `FailureBundle::new` stays infallible,
so the bounds live in `encode` and `decode`.

- **Form 1.** The tag 1, written as the stored form writes its tag (a `postcard` varint, the one byte `01`), then
  the `postcard` encoding of four fields in order with no framing between them: the build (text of 1 to
  `MAX_BUILD_LEN` = 256 bytes), the seed (`u64`), the invariant (text of 1 to `MAX_INVARIANT_LEN` = 256 bytes)
  and 0 to `MAX_ARTIFACTS` = 64 artifacts, a sequence of `Locator`, which bounds each location itself. The three
  bounds are working figures that no measurement backs (OQ3 of the durable intake specification, #53); a
  measurement that needs another figure changes the constant in a new entry. That holds until the first store of
  bundles that outlives a test run, the trigger the record form's rules bind from. From then on a bound never
  falls under tag 1, since bytes stored at the old figure would stop decoding: a lower figure binds `encode`
  alone, and `decode` keeps reading form 1 up to 256 build bytes, 256 invariant bytes, 64 artifacts and
  `Locator::MAX_LEN` bytes a locator. A raise either ships the reader's wider bound before any writer uses it or
  takes a new form tag, because an older reader answers `TooLong` for wider tag 1 bytes, not `Version`. A new
  form adds its own vectors and leaves these two as they are. The unit cases pin two vectors: build `b`, seed 1,
  invariant `i`, no artifact gives `01 01 62 01 01 69 00`, and build `build-7`, seed 300, invariant `i2`, one
  artifact `a/b` gives `01 07 62 75 69 6c 64 2d 37 ac 02 02 69 32 01 03 61 2f 62`. Both were derived by hand
  from the codec's wire rules, and the codec writes them as derived.
- **The key stays outside the payload.** The key is the producer's delivery key and stands in the event's
  delivery id, so the bytes are a function of the four fields alone: one bundle handed over under two keys of one
  source is two events over one blob.
- **`BundleError`** is the form's own error, since the stored form's `FormError` names a record kind and has no
  variant for a refused key. It is `#[non_exhaustive]` and `Copy` with six variants: `Key(TextError)`, `TooLong`,
  `Truncated`, `Version { found }`, `Malformed` and `TrailingBytes`. `encode` refuses, in field order, an empty
  build or invariant with `Malformed` and a field past its bound with `TooLong`, so `encode` and `decode` report
  the same defect first for a bundle whose fields hold two; `arrival` checks the key first because the key is
  the arrival's first field and only `arrival` checks it. `decode(key, bytes)` reads the tag
  as a varint into a `u64` (`Truncated` for bytes that end inside it, `Malformed` for a varint longer than a
  `u64`), refuses a tag other than 1 with `Version`, then reads each field in order with its bound, and checks for
  a trailing byte last; of two defects the earlier in that order is reported. The build's and the invariant's
  length and the artifact count are bounded before the bytes they count are read, so a length of 257 is `TooLong`
  whether its bytes are cut or outside UTF-8. Bytes that end inside a field give `Truncated`; text outside UTF-8,
  an empty text and a locator its type refuses give `Malformed`, so the six variants stay six. The dozen lines of
  helpers this needs (the tag read, the map from the codec's error, the trailing-byte check) are repeated in the
  file: the stored form's helpers are private to their module and return its error. A locator's bytes are checked
  present (`Truncated` otherwise), then its length against `Locator::MAX_LEN` before the bytes are read as text,
  so a long locator is refused with `Malformed` without its text being copied.
- **No comparison with the re-encoding.** `decode` accepts a varint that carries a needless byte, in the tag or
  a field. The comparison of the bytes with their own re-encoding, which the stored form makes, waits for the
  first reader of a stored bundle; until then nothing reads a bundle back from storage. The one blob of a bundle
  under two keys holds for bytes that `encode` wrote; a payload under the kind that another writer padded decodes
  to the same bundle under another hash, and that comparison is what will find it.
- **The arrival.** `arrival()` gives the key as a `DeliveryKey`, refused with `Key` and the type's reason before
  any refusal of `encode`; the kind `FAILURE_BUNDLE_KIND`, `failure-bundle`, one text for every form version,
  since the version tag stands in the payload; no subject, no task and no correlation id; and the encoding as the
  payload. The kernel stores the bytes by hash and no kernel code decodes them, so `bind` gives a bundle's event
  a new task that serves the scope's goal.
- **What waits.** Accessors of the bundle's fields and a public `BundleKey::as_str` wait for the first code
  outside the core that reads a stored bundle's fields; until then a bundle is compared whole, by its equality.

Package 2's kernel cases stand in `crates/tod-kernel/tests/acceptance_p2.rs`, eight under `acceptance::p2::`,
over the in-memory adapters with a scripted intake in the test file. The file holds its own `TOD_SEED` reader and
stream, since the sealed file's are private to it. The unregistered source and the read of size zero answer as
the reference kernel answers today, in a case of their own that asserts the error value, the commit count, the
stored state and the scripted call log, and leaves the record store's reads uncounted: the in-memory store counts
commits alone, and a wrapper of the record store port in a test file would break each time the port gains a
method. The scripted intake wraps the wiring's own intake and logs a read's `after` and `max` and an
acknowledgement's `through` as the kernel passed them, so a case reads the order and the positions of the
kernel's port calls from the log rather than from the adapter's final state. The health cases move the store's
clock past each good check's bound while each failure stays within its own, so a kernel that ages a source from
its good check alone, or from a sibling's, reads stale where the cases expect unreadable.

The fixture gained three parts after defects planted in a scratch copy of the kernel passed the cases. The
scripted intake holds a source's next reads in order, so a case fails the read of a call's second chunk and
shows the first chunk stored and acknowledged beside the stored failure. It loses a source's next
acknowledgement, so the call answers `Unavailable` and the next empty read's acknowledgement moves the
acknowledged position. The first worker's clock stands behind a hook that runs a second kernel handle's whole
`intake` at the kernel's next reading of it; the kernel reads that clock to mint an id, between its read and its
commit, so a case holds two handles on one read's deliveries with no wrapper of the record store. The planted
defects were a later chunk's failure left unstored, an acknowledgement's error swallowed, and a cursor put under
a version read again just before the commit.
