# Each record kind has its own stored-form level
Area: Stored form

This entry corrects five sentences of "A stored body is a tag and the record's struct"
(`34-a-stored-body-is-a-tag-and-the-record-s-struct.md`), three of "The rules that keep stored bytes stable"
(`34-the-rules-that-keep-stored-bytes-stable.md`), and one each of "The stored form's cases hold the values a lossy
writer would change" (`34-the-stored-form-s-cases-hold-the-values-a-lossy-writer-would.md`) and "A body is at most
1 MiB" (`34-a-body-is-at-most-1-mib.md`). The rest of each entry stands.

The sentences replaced. In the first entry: the form level as `SchemaVersion::INITIAL`, which "is 1 and serves all
eleven kinds, and the form adds no second constant"; `encode` refusing a record whose `schema_version` "is not the
level"; a tag above "the level"; "level 1 has no lower level, so no such copy exists yet"; and "At level 1 every
accepted body yields a record at the current level". In the second entry: "Until then the level stays 1"; the first
raise that "splits the reader's highest level from the writer's level"; and "A frozen copy of an old shape names only
frozen types and literal defaults". In the third entry: its six lists of the eleven kinds and "The golden table stays
at 21 bodies". In the fourth: `decode` refusing longer bytes "at the current level". The count of kinds on this
change's base is eleven.

## The rules of the first raise

- **A level for each kind, from one rising sequence.** `RecordKind::level` gives each kind its level: 2 for `Event`
  and `TraceEntry`, 1 for every other kind, each of which keeps its level 1 shape and every stored byte. The store's
  form level, `tod_core::records::FORM_LEVEL`, is the highest level of any kind, computed over `RecordKind::ALL`, and
  the next raise of any kind takes 3. A dense count for each kind would let an older binary open a store whose raised
  rows it cannot read. A new kind enters at level 1, and the match in `RecordKind::level` names every kind, so a new
  kind takes its level in the commit that adds it.
- **The reader.** `decode` takes a kind's bodies up to that kind's level and refuses a higher tag as before, with the
  kind's level as `reader`: 1 for a kind at level 1, also in a store at form level 2. A tag below the level selects a
  private frozen copy of that level's shape, `EventLevel1` or `TraceEntryLevel1` in
  `crates/tod-core/src/records/form/level_1.rs`. The body is read whole as the frozen value, its own `schema_version`
  is compared with its tag (`TagMismatch`), the body with the frozen value's own encoding under that tag
  (`NotCanonical`), and only then is the value filled to the current shape: `schema_version` at the kind's level,
  `DeliveredBy::Unrecorded` for an event, `Cause::Legacy` with every other later field absent and `inputs` empty for a
  trace entry. The lower path refuses in the current path's order, after the bound on the stored bytes, so a lower body
  over `MAX_BODY_LEN` bytes is `TooLarge`. `decode` never encodes the filled record, whose own body is its level 2
  body.
- **The writer.** `encode` refuses a record whose `schema_version` is not its kind's level with `NotCurrent`, which
  reports the kind and the record's own version. Both adapters answer `Invalid` for such a put, since both judge a put
  through the serializer `encode` runs. Both admit a trace entry with any of the three causes.
- **The store.** A new SQLite store's `meta` row holds form level 2, and `open` and `from_connection` raise a store
  below it in one write transaction, as "The store's form level is raised at open" in this directory states. No
  binary lowers a level.
- **One end event.** Three clauses hold until the first store that outlives a test run; the change that first makes a
  binary open a store for work adds the decision entry that ends them. (a) The reader and the writer of a raise land in
  one change. (b) The level 2 shapes of the two kinds may change in place, as the level 1 shapes of the nine other
  kinds may today; such a change promises nothing for a body an earlier head wrote, its commit edits the level 2
  golden constants it moves, and its decision entry says so. (c) A variant appended to a stored enum, a new variant of
  `Key` among them, joins every record that holds it with no raise, and a new kind enters at level 1; two heads at one
  form level may then differ in the values they accept, and the earlier reads the later's body as damage.
- **What stands from this change on.** The level 1 shapes of `Event` and `TraceEntry`, their four level 1 golden
  constants, and what a level 1 body fills to. A frozen copy names the live types of its fields; a change by any
  ticket to the bytes or the accepted values of such a type gives the copy its own copy of the type in the same commit.
  The cases of `crates/tod-core/src/records/form/tests.rs` that pin what those types accept are
  `the_bounds_of_stored_texts_are_the_level_1_bounds`,
  `each_label_type_reads_its_39_bytes_and_refuses_every_other_ascii_byte`,
  `each_text_type_refuses_an_invalid_value_beside_one_at_its_bound`, `each_counter_refuses_a_value_below_its_start`,
  `event_status_variants` and `payload_ref_variants`: an edit of any of them owes the frozen copy its own copy of the
  type. The names the next ticket's test file fixes stand too: the fields `cause`, `inputs` and `outcome`; the three
  variants of `Cause`; `inputs` as a list of keys; `Outcome` with `Completed` and `Failed`, a failed outcome built
  through `Outcome::failed`, which takes the class and the code.
- **One limit.** For an event the level 2 body is one byte longer than its level 1 body, so a level 1 event body of
  exactly `MAX_BODY_LEN` bytes reads and a put of that event is `Invalid`; the host's `RunReply::Record`, which
  encodes the record it serves, refuses such an event as `TooLarge` as well. Such a body needs about 65,000
  subjects.

## The class of the change

The edit is backward compatible only: an earlier reader refuses tag 2 with `NewerThanReader`, and an earlier binary
refuses the raised store with `NewerFormLevel`. Readers come first, which one change that holds both the reader and
the writer meets until the end event. A rollback of the binary across this change is not safe, since no binary lowers
a level: from this binary's first `open` of a store, an earlier binary refuses that store with `NewerFormLevel`,
whether or not a level 2 body was written, and only a copy of the store taken before that `open` takes the earlier
binary back. An earlier binary's handle that was open when the raise ran answers `Refused` for a level 2 body of its
kind, serves the level 1 rows, and is quarantined at its next commit, since the moved `meta` row no longer holds the
level its checks found. The run protocol reads its records through the same `decode`; host and peer are one build, so no case
covers a level 1 body that a peer sends, and this limit stands until two builds exchange records.

## The golden constants after this change

Three classes stand. The four level 1 constants of `Event` and `TraceEntry` (110, 174, 128 and 152 bytes) are frozen:
they moved, with their hex text unedited, from the goldens table to the frozen reader's table `LEVEL_1_GOLDENS`. The
17 level 1 constants of the nine other kinds and the four level 2 constants of the two kinds (a plain event of 111
bytes, a full one of 182, a plain trace entry of 135, a full one of 275) may change beside a decision entry until the
end event, and are frozen from it. The goldens table holds 21 bodies, the base's 21 less the four level 1 bodies plus
the four level 2 bodies, and the frozen reader's table four. The by-hand golden of `Event` holds its level 1 list,
read through the fill, and its level 2 list; `TraceEntry` has a level 2 by-hand golden; each variant of `Cause`,
`DeliveredBy`, `Outcome` and `FaultClass` has a golden, and the number past each enum's last variant is refused.

## The cases on the tag and the version

The seven cases on the tag and the version run for each kind at its own level: over the goldens table with the
kind's own numbers (the tag above is the level plus one, the version byte stands behind the fields that follow
`schema_version`), and over the frozen reader's table for the two kinds. Their oracle for a lower body compares the
record's encoding with the bytes raised: tag 2 and version 2, with the fill's bytes behind (`00` for an event, seven
`00` bytes for a trace entry). Two assertions that ran over the level 1 constants of the two kinds keep those
constants and now read `Truncated`: the bodies `[2]`, `[2, 0xff]` and `[2, 0, 0]`, and a padded tag `82 00` over a
level 1 golden, since tag 2 selects the level 2 shape, which ends after the level 1 body.

The lossy writer's cases hold seven lists of the eleven kinds, `inputs` among them, and the seven options of a trace
entry. `seeded` keeps each optional field of a kind set at some seeds and empty at others: optional field `j` of a
kind is set where bit `j` of the seed is 1, for the first six options of a kind, and a trace entry's seventh option,
`outcome`, is set where the seed holds an odd count of one bits, so over the seeds 0 to 63 it is set in half the
records and apart from each single bit.
