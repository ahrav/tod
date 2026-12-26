# The spend record rises to form level 3 for a hold's call
Area: Stored form

This is the second raise under `190-each-record-kind-has-its-own-stored-form-level.md`, by that entry's rules. A hold of
the spend row gains its call as a last field, for the pass of
`528-a-run-s-start-clears-the-holds-that-dead-runs-left.md`. A deployed store holds level 1 spend rows, so the shape does
not change in place.

## The rules of this raise

- **The level.** `RecordKind::Spend` rises from level 1 to level 3, since by entry 190 "the next raise of any kind takes
  3". `FORM_LEVEL`, the highest level of any kind, is 3, and the next raise of any kind takes 4. `Event` and `TraceEntry`
  stay at 2, and each other kind at 1. The compile-time assertion beside `FORM_LEVEL` holds these three levels.
- **The shape.** `Hold` gains `call: Option<(RunId, u64)>` behind `reserved_at`. Absent, it is the one byte `00`. Present, it
  is `01`, the run id's 16 bytes and the position as a varint, so a hold is 1 byte longer with no call and 18 bytes longer
  with a call at a position below 128. No other field of the row moves.
- **The reader.** `decode` reads a spend body tagged 1 through `SpendLevel1` and `HoldLevel1`, private frozen copies in
  `crates/tod-core/src/records/form/level_1.rs`, with the refusals that entry 190 states for a lower body, and fills each
  hold with no call. A spend body tagged 2 is `Malformed`, whatever follows the tag and once the length bound holds: no
  binary wrote one, so level 2 of this kind has no shape. A tag above 3 is `NewerThanReader` with the reader 3.
- **The writer.** `encode` writes level 3 alone, and `Spend::new` stamps `RecordKind::Spend.level()`. A put of a spend row
  with the version 1 or 2 is `Invalid` on both adapters. A stored level 1 row keeps its bytes until the next put of its
  scope's row.
- **The store.** A new SQLite store's `meta` row holds form level 3, and `open` and `from_connection` raise a store at
  level 1 or 2 to 3, as `190-the-store-s-form-level-is-raised-at-open.md` states.
- **What ends.** Clause (b) of entry 190's end event lets the level 1 shapes of the kinds at level 1 change in place. For
  `Spend` that leave ends here: its level 1 shape, its two level 1 golden constants and what a level 1 body fills to are
  frozen. The level 3 shape of `Spend` stands under clause (b) in the place of its level 1 shape.
- **One limit.** A level 1 row of `h` holds is `h` bytes longer at level 3. A level 1 row within `h` bytes of `MAX_BODY_LEN`
  reads, and the next put of it is `Invalid`. A hold of the kernel takes at least 18 bytes, so such a row needs tens of
  thousands of standing holds.

## The class of the change

The edit is backward compatible only: this reader takes level 1 and level 3 bodies, and an earlier reader refuses tag 3
with `NewerThanReader`. Reader and writer land in one change, as clause (a) of entry 190 allows. A rollback of the binary
across this change is not safe, since no binary lowers a level. Once this binary has raised a store, an earlier binary
refuses it with `NewerFormLevel { found: 3, known: 2 }`, whether or not a level 3 body was written. A copy of the store
taken ahead of the raise takes the earlier binary back. A handle of the earlier binary that was open when the raise ran is
quarantined at its first commit that compares the `meta` row.

## The golden constants after this change

The frozen reader's table `LEVEL_1_GOLDENS` holds six bodies: the four of `Event` and `TraceEntry`, and the two of `Spend`
(38 and 76 bytes), whose hex text moved there unedited from the goldens table. The goldens table keeps 25 bodies, with the
two of `Spend` at level 3: the plain row of 38 bytes, and a full row of 95 bytes with one hold that names a call and one
that names none. `spend_golden_by_hand` states both levels field by field, with the first hold linked and unlinked.

## The cases on the tag and the version

The cases of entry 190 run over `Spend` at both levels. The oracle for a raised spend body puts one `00` byte behind each
hold's `reserved_at`, since the fill stands inside the list and not at the body's end. `a_spend_body_tagged_2_is_malformed`
reads the four goldens under tag 2, with their own version and with version 2. `a_hold_s_call_of_zero_bytes_stays_set`
keeps a call of a zero run id at position 0 apart from no call.

## The clauses of entry 190 this file replaces

- "`RecordKind::level` gives each kind its level: 2 for `Event` and `TraceEntry`, 1 for every other kind".
- "the next raise of any kind takes 3".
- "A compile-time assertion beside `FORM_LEVEL` holds `Event` and `TraceEntry` at level 2 and every other kind at level 1,
  since `decode` reads every tag below a kind's level through the level 1 copies of those two kinds".
- "A new SQLite store's `meta` row holds form level 2".
- "The frozen reader's table holds four", and of its list of constants that may change until the end event, the two of
  `Spend`.

## Rustdoc that this entry holds

The builders' comment check refused three wordings of each of two sentences, so both keep their earlier text. The rustdoc of
`decode` names `Event` and `TraceEntry` alone among the kinds it reads below their level: it also reads a `Spend` with tag 1
through `level_1::spend`, and answers `Malformed` for a `Spend` with tag 2. A test's doc in
`crates/tod-store-sqlite/tests/store_file.rs` says that `open` commits "the change to level 2" on a store at form level 1:
`open` raises it to `FORM_LEVEL`, which is 3.
