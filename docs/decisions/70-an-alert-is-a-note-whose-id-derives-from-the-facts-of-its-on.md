# An alert is a note whose id derives from the facts of its onset
Area: Records

`crates/tod-core/src/records/alert.rs` holds `AlertKind` (`StaleIntake`, `OldWork`, `Pause`, with the codes 1, 2 and
3) and `Alert`, one variant for each kind: `StaleIntake { source, onset }` and `OldWork { source, onset }` are about
the source's cursor, and `Pause { scope, onset, expected }` is about the store's scope. Each kind has one text with
no evaluation time: `tod alert v1: stale intake`, `tod alert v1: old work` and `tod alert v1: pause`.

The id is `NoteId::mint(onset, draw)`, and none where the onset passes 2^48 - 1 ms. It keeps the layout of "Ids are
48 bits of time and 80 random bits, minted by a pure function" and takes its time and draw from other sources: the
onset, and a digest in place of the entropy port. The draw is the first 16 bytes
of a BLAKE3 digest as a big-endian `u128`, of which `mint` keeps the low 80 bits. The digest's input is framed as
the operation id's derivation frames its fields: the version byte `01`, then each field as its length in 8
little-endian bytes and its bytes. Field 1 is the kind's code, one byte. Field 2 is the subject's record kind code
and its key bytes as one field (`0a` and the source's text for a cursor; `01` and the id's 16 bytes for a scope).
For a pause, field 3 is the store version that the pause's commit expects of the store's scope, in 8 little-endian
bytes, 0 where the record is absent. The onset stands in the id's time and stays out of the digest, so every
evaluation of one episode names one id, and a second pause at an unchanged store time is a second id.

The core's tests pin three known answers, which the crate produced at its first run exactly as the ticket gives
them: a stale-intake alert of the source `ci` with the onset 1,700,000,060,000 ms has the id
`018bcfe65260503aa2101e6a6470a7e8`; an old-work alert of the same source and onset
`018bcfe65260b4f6f2953323da6ca292`; a pause of `ScopeId::STORE` at 1,700,000,000,000 ms that expects version 0
`018bcfe568004a8fd8d2f1031035e339`.

`Alert::note(scope, compartment, at)` builds the alert's `Note` from the subject's scope and compartment and the
store's time: the derived id, the hash of the kind's text as `body`, the subject's key as its one source and no
subject id. The kernel's `raise_alerts` builds its notes through it, and the operator's `pause` of U8, a later unit, is to
build the pause note through it too.
