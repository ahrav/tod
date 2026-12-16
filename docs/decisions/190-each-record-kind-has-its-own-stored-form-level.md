# Each record kind has its own stored-form level
Area: Stored form

This entry corrects seven clauses, in six sentences, of "A stored body is a tag and the record's struct"
(`34-a-stored-body-is-a-tag-and-the-record-s-struct.md`), three of "The rules that keep stored bytes stable"
(`34-the-rules-that-keep-stored-bytes-stable.md`), two of "The stored form's cases hold the values a lossy writer
would change" (`34-the-stored-form-s-cases-hold-the-values-a-lossy-writer-would.md`), one of "A body is at most
1 MiB" (`34-a-body-is-at-most-1-mib.md`), two of "The frame's body bound is the largest stored body plus a record
reply's envelope" (`76-the-frame-s-body-bound-is-the-largest-stored-body-plus-a-rec.md`) and one of "The runner
polls, answers and stops a run with a scripted peer" (`76-the-runner-polls-answers-and-stops-a-run-with-a-scripted-pee.md`).
It completes "Intake admits only an event that a binder can bind"
(`58-intake-admits-only-an-event-that-a-binder-can-bind.md`). The rest of each entry stands.

The sentences replaced. In the first entry: the form level as `SchemaVersion::INITIAL`, which "is 1 and serves all
eleven kinds, and the form adds no second constant"; `encode` refusing a record whose `schema_version` "is not the
level"; a tag above "the level"; "level 1 has no lower level, so no such copy exists yet"; "At level 1 every
accepted body yields a record at the current level"; and two that hold at the kind's level alone, that the last
refusal is of "a body other than the record's own" and that `decode` refuses "a body that is not the one `encode`
gives for the record it decodes to": below the kind's level the body is compared with the encoding of its frozen
value under its own tag, before the fill, and `encode` of the filled record gives the raised body, except at the
length of "One limit" below, where it is `TooLarge`. In the second
entry: "Until then the level stays 1"; the first raise that "splits the reader's highest level from the writer's
level"; and "A frozen copy of an old shape names only frozen types and literal defaults". The second entry's clause
on which release raises a store's form level, and on how the open-time and commit-time checks treat a release whose
reader level is above its writer level, stands: the first raise that splits the two levels owes it. In the third
entry: its six lists of the twelve kinds and "The golden table stays at 21 bodies". In the fourth: `decode` refusing
longer bytes "at the current level". In the fifth: "every record the store admits crosses in one frame", and that a
record reply "carries the record's stored body", each of which holds for a record that `records::encode` accepts.
In the sixth: a record crosses as its kind's code and "its stored body"; for a reply of either, the body is the one
`records::encode` writes, which for a row read below its kind's level is the raised body. In the entry
it completes: an unbound event that the intake of this binary admits stays bindable, and the exception of "One
limit" below holds for a level 1 row. The count of kinds on this change's base is twelve.

## The rules of the first raise

- **A level for each kind, from one rising sequence.** `RecordKind::level` gives each kind its level: 2 for `Event`
  and `TraceEntry`, 1 for every other kind, each of which keeps its level 1 shape and every stored byte. The level 1
  form of `Task` is the form that landed with ticket 174
  (`174-one-stored-bit-on-the-task-turns-a-park-behind-a-settlement.md`), changed in place ahead of the first
  deployment, and the first raise of the task record's level follows the first store that outlives a test run. The
  store's form level, `tod_core::records::FORM_LEVEL`, is the highest level of any kind, computed over
  `RecordKind::ALL`, and the next raise of any kind takes 3. A dense count for each kind would let an older binary
  open a store whose raised
  rows it cannot read. Until the end event below a new kind enters at level 1; the level of the first kind added
  after it is the decision panel's (Q15). The match in `RecordKind::level` names every kind, so a new kind takes its
  level in the commit that adds it. A compile-time assertion beside `FORM_LEVEL` holds `Event` and `TraceEntry` at
  level 2 and every other kind at level 1, since `decode` reads every tag below a kind's level through the level 1
  copies of those two kinds: a raise of any kind fails the build there until `decode` selects a frozen copy by the
  exact kind and tag.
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
  reports the kind and the record's own version. Both adapters answer `Invalid` for such a put on an available
  handle, since both judge a put through the serializer `encode` runs; a stopped in-memory handle and a quarantined
  SQLite handle answer `Unavailable` first, as the port states. Both admit a trace entry with any of the three causes.
  Each constructor stamps its kind's `RecordKind::level`, so a raise edits the level in one place.
- **The store.** A new SQLite store's `meta` row holds form level 2, and `open` and `from_connection` raise a store
  below it in one write transaction, as "The store's form level is raised at open" in this directory states. No
  binary lowers a level.
- **One end event.** Three clauses hold until the first store that outlives a test run; the change that first makes a
  binary open a store for work adds the decision entry that ends them. (a) The reader and the writer of a raise land in
  one change. (b) The level 2 shapes of the two kinds may change in place, as the level 1 shapes of the ten other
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
  `event_status_variants` and `payload_ref_variants`: an edit of any of them that changes the bytes or the accepted
  values of a shared type owes the frozen copy its own copy of the type. The builders' comment check refused the
  module doc of `form/level_1.rs` that points here and a comment line at each of the six cases, so this entry holds
  the rule alone. The names the next ticket's test file fixes stand too: the fields `cause`, `inputs` and `outcome`; the three
  variants of `Cause`; `inputs` as a list of keys; `Outcome` with `Completed` and `Failed`, a failed outcome built
  through `Outcome::failed`, which takes the class and the code.
- **One limit.** For an event the level 2 body is one byte longer than its level 1 body. A level 1 event body of
  exactly `MAX_BODY_LEN` bytes reads, and a put of that event is `Invalid` on an available handle. The host's
  `RunReply::Record` serializes the record it serves through `records::encode`, which returns `TooLarge` for such an
  event: the reply's serialization fails, and a framed runner's `answer` returns `Refused` and ends the run as
  `Broken`; `RunRefusal::TooLarge` stays the refusal of a wake context. A second length meets the same limit: an
  unbound level 1 event of `MAX_BODY_LEN - 16` bytes, which an earlier binary's intake admitted because its bound
  body fit exactly, reads, and each binder's put of it (`bind`, `register_wait`, a step's new wait and
  `settle_wait`) is `Invalid`, so the binder answers `TooLarge` and the event stays `Pending`. Before this binary
  first opens a store, by `open` or by `from_connection`, the host stops intake and every other writer of the
  earlier binary and keeps them stopped until the raise; on the earlier binary it marks `Handled` every pending level
  1 event whose next put would pass the bound, one already bound at `MAX_BODY_LEN` bytes as well as one unbound at
  `MAX_BODY_LEN - 16`, since a bind alone leaves the handled put still to come; and it takes a copy of the store at
  level 1 with every connection closed, which the rollback below and the recovery of a failed raise in "The store's
  form level is raised at open" rest on. Neither constructor checks for such events. Such bodies need about 65,000
  subjects.

## The class of the change

The edit is backward compatible only: an earlier reader refuses tag 2 with `NewerThanReader`, and an earlier binary
refuses the raised store with `NewerFormLevel`. Readers come first, which one change that holds both the reader and
the writer meets until the end event. A rollback of the binary across this change is not safe, since no binary lowers
a level: once `open` or `from_connection` of this binary has committed the raise, an earlier binary refuses that
store with `NewerFormLevel`, whether or not a level 2 body was written, and only a copy of the store taken at level 1
before that raise takes the earlier binary back. A call that failed, `Busy` or another refusal, leaves the store at
level 1 or, where its `COMMIT` failed after durability, at level 2, so the level the `meta` row holds decides. An
earlier binary's handle that was open when the raise ran answers `Refused` for a level 2 body of its kind, and for a
`scan` or an indexed read that decodes one, which fails whole; it serves a level 1 row by `get` and by any read that
decodes no level 2 row. `pending_event_summary` counts index columns alone and answers over level 2 pending events,
so its answer is no proof that those rows read on that handle. Its first commit that reaches the `meta` comparison quarantines it, since the moved `meta` row
no longer holds the level its checks found. The run protocol reads its records through the same `decode`; host and peer are one build, so no case
covers a level 1 body that a peer sends, and this limit stands until two builds exchange records.

## The golden constants after this change

Three classes stand. The four level 1 constants of `Event` and `TraceEntry` (110, 174, 128 and 152 bytes) are frozen:
they moved, with their hex text unedited, from the goldens table to the frozen reader's table `LEVEL_1_GOLDENS`. The
19 level 1 constants of the ten other kinds and the four level 2 constants of the two kinds (a plain event of 111
bytes, a full one of 182, a plain trace entry of 135, a full one of 275) may change beside a decision entry until the
end event, and are frozen from it. The goldens table holds 23 bodies: the 21 of the eleven kinds before `Spend` less
the four level 1 bodies plus the four level 2 bodies, and the two of `Spend`. The frozen reader's table holds four.
The by-hand golden of `Event` holds its level 1 list,
read through the fill, and its level 2 list; `TraceEntry` has a level 2 by-hand golden; each variant of `Cause`,
`DeliveredBy`, `Outcome` and `FaultClass` has a golden, and the number past each enum's last variant is refused.

## The cases on the tag and the version

Five of the seven cases on the tag and the version read stored bodies, each kind at its own level: over the goldens
table with the kind's own numbers (the tag above is the level plus one, the version byte stands ahead of the fields
that follow `schema_version`), and over the frozen reader's table for the two kinds. `seeded_records_round_trip` and
`encode_refuses_a_record_off_the_level` start from each kind's record at its own level and read neither table.
The oracle for a lower body compares the
record's encoding with the bytes raised: tag 2 and version 2, with the fill's bytes behind (`00` for an event, seven
`00` bytes for a trace entry). Two assertions read `Truncated` for `Event` and `TraceEntry`: the literal bodies
`[2]`, `[2, 0xff]` and `[2, 0, 0]`, and a padded tag `82 00` over each level 1 golden, since tag 2 selects the
level 2 shape, which ends after the level 1 body.

The lossy writer's cases hold eight lists of the twelve kinds, `inputs` among them, and the seven options of a trace
entry. `seeded` keeps each optional field of a kind set at some seeds and empty at others: optional field `j` of a
kind is set where bit `j` of the seed is 1, for the first six options of a kind, and a trace entry's seventh option,
`outcome`, is set where the seed holds an odd count of one bits, so over the seeds 0 to 63 it is set in half the
records and apart from each single bit.

## Rustdoc that this entry holds

Three doc sentences that turned false with this change are deleted, and this entry states what they said wrongly.
The rustdoc of `decode` held "`kind` alone selects the shape, and a body holds no kind code, so bytes written for one
kind may decode as another; a store reads `kind` from its row and compares the decoded record's key with the row's
key": the tag also selects the shape, the frozen copy below the kind's level, and "A stored body is a tag and the
record's struct" keeps the rule that a body holds no kind code and that a store compares the decoded key with its
row's key. The module doc of `form/tests.rs` held "The goldens pin the level 1 stored-form bytes. A golden changes
only beside an entry of `docs/decisions/` that says why": the goldens table holds the bytes `encode` writes for each
kind at its level, and the four level 1 constants of `LEVEL_1_GOLDENS` are frozen, as "The golden constants after
this change" above states. The doc of `every_bit_flip_of_a_golden_is_refused_or_its_own_body` held that each change
"gives an error or a record whose own body is the changed bytes": for a body below the kind's level the record
encodes to the changed bytes raised, as the doc of `decodes_to_its_own_body` states. The module doc of
`records/day_one.rs` keeps "Each `new` follows the rule under "What a record's constructor takes"", since the
builders' comment check refused its deletion; "What the level 2 fields of Event and TraceEntry mean" holds the version
stamp each `new` sets, its kind's `RecordKind::level`. The rustdoc of `run::MAX_FRAME_BODY_LEN` reads "A record whose
body holds at most `records::MAX_BODY_LEN` bytes fits in one frame", where the body is the one `records::encode`
writes, as the replaced sentences of the two frame entries above state.
