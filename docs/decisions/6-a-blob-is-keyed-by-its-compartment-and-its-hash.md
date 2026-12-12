# A blob is keyed by its compartment and its hash
Area: Ports

`BlobStore`, in `crates/tod-core/src/ports/blob_store.rs`, has `put(compartment, bytes)`, which returns
`ContentHash::of(bytes)`, and `get(compartment, hash)`, which returns the bytes or `None`. A blob belongs to the
compartment it was put in: the same bytes put in two compartments are two blobs, and a hash put in one
compartment reads as absent from every other, so a read of a payload is bounded by the compartment that the
read authority checks. A second put of the same bytes in one compartment keeps one blob and returns the same
hash, so a retried put is harmless. `InMemoryBlobStore` keeps a `BTreeMap` keyed by compartment and hash and
has no control. Its suite, `conformance(store, run)`, mints two fresh compartments from `run` and asserts the two
rules of the port with the ways around them: an absent hash before the first put, empty bytes as a blob, a second
blob that leaves the first, a blob of the second compartment that the first lacks, and the same bytes put in both
compartments, read back from each.
