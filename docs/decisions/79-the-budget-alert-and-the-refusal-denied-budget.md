# The budget alert and the refusal Denied(Budget)
Area: Kernel verbs

`AlertKind` gains `Budget`, with the code 4 and the text `tod alert v1: budget`, and `Alert` gains
`Budget { scope, onset, version }`. It adds to ticket 70's alert kinds
(`70-an-alert-is-a-note-whose-id-derives-from-the-facts-of-its-on.md`): `subject()` is `Key::Scope(scope)`,
`onset` is the scope row's `created_at`, and `version` is the store version of the scope row that the refusing
plan read. The id is `NoteId::mint(onset, draw)` with ticket 70's framing: field 1 the byte `04`, field 2 the
byte `01` (the scope's record kind code) and the scope id's 16 bytes, and a third field, `version` in 8
little-endian bytes. An onset past 2^48 - 1 ms has no id, and the reservation then answers `OutOfRange` with
nothing written. `version` is the version the plan read, unlike the pause's `expected`, which is one less than
its record's version.

The three known-answer ids of the issue are the crate's: for the scope `ScopeId::mint(Timestamp::from_millis(1),
1)` and the onset 1,700,000,000,000 ms, version 1 gives `018bcfe56800c90b2be8b1f631288b7e` and version 2
`018bcfe568007867efad03c20621b96c`; the store's scope at that onset and version 1 gives
`018bcfe56800ff6c9951d0a491fe2e1d`.

`DenialKind` gains `Budget`, whose `Display` text is "budget denied": `reserve_spend` answers
`Denied(Budget)` where the scope's sum plus the requested amount passes the cap. One note stands for the
refusals under one store version of the scope row, so a refusal that finds the note commits nothing, and a
fixture commit that moves the scope row (a raised cap, a cap set back) starts a new episode with a note of its
own. The id holds neither the refusal's time nor the cap's value, so two workers with skewed clocks refuse into
one note, and a cap set back to an earlier value under a newer version gives a new note.

This settles the second half of ticket 53's open question OQ7: a refusal at the cap shares no field with the
pause. It reads and writes no `paused_at`, stops no `bind` and no `dispatch`, and the pause shares no field
with the spend row. The status printer names the kind `budget` and prints its subject as `store` for the
store's scope and as the scope id's 32 hexadecimal digits otherwise; `tod status` lists no budget alert in this
increment.

`KernelError::TooLarge` names its second cause in its text: "the commit exceeds the transaction bound or a
record's stored body exceeds its bound". Both store adapters answer `Invalid` for a row whose stored body would
pass `MAX_BODY_LEN`, which `commit_error` maps to `TooLarge`.
