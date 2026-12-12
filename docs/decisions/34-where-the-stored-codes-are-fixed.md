# Where the stored codes are fixed
Area: Stored form

This replaces the sentence of "What the other supporting values hold" that gives "the stored code of each kind,
and a reader's handling of a code it does not know" to the first adapter that writes bytes. The core's stored form
now fixes the codes, since every adapter and the trace manifest store the same bytes: a record kind's code is
`RecordKind::code` above, and a `PortErrorKind` is stored as its variant's number in declaration order, pinned by
a golden for each variant. A reader refuses a stored `PortErrorKind` number past the last variant with
`InvalidValue`; it never reads one as `OutcomeUnknown`, which is the fallback of a caller outside the core for an
in-memory kind it does not know, and the Rust enum stays `#[non_exhaustive]` for that caller. Once the stability
rules bind, a new `PortErrorKind` is appended and raises the level. A store's handling of a record kind code it
does not know stays with that store's adapter.
