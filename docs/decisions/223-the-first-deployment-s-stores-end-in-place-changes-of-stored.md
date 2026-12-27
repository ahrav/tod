# The first deployment's stores end in-place changes of stored shapes
Area: Stored form

This is the end event that "One end event" of `190-each-record-kind-has-its-own-stored-form-level.md` asks for. It
stands in the commit that gives the binary the word `serve`. From that commit a built binary can start the service, and
the stores that the first deployment's service makes are the first that outlive a test run. Each region's host of that
deployment holds its own stores.

From this commit a stored shape changes only by a level raise that is read before it is written. That entry's three
clauses, which held "until the first store that outlives a test run", end here:

- "(a) The reader and the writer of a raise land in one change." A release that reads a raised level now stands on every
  host that opens the store before a release writes that level. The next raise is therefore the first that splits the
  reader's highest level from the writer's, and it owes what `34-the-rules-that-keep-stored-bytes-stable.md` asks of that
  raise. Today `RecordKind::level` is both. `open` raises a store's form level to `FORM_LEVEL`, the highest level of any
  kind, and refuses a store above it. The split also parts `FORM_LEVEL`: `open` raises a store to the writer's highest
  level and refuses a store above the reader's. So a release that only reads the new level leaves the store's form level as
  it is, and still opens a store that the next release raised.
- "(b) The level 2 shapes of the two kinds may change in place, as the level 1 shapes of the ten other kinds may today".
  No stored shape of any kind changes in place, that of `Connection` among them.
- "(c) A variant appended to a stored enum, a new variant of `Key` among them, joins every record that holds it with no
  raise, and a new kind enters at level 1". An appended variant of an enum other than `Key` raises each
  kind that holds the enum. What a new variant of `Key` costs the kinds that hold keys, and at which level the new kind
  enters, is the decision panel's question Q15. No change adds a kind or a variant of `Key` until the panel has answered it.
  Q15 reopens the sentence of `79-spend-is-the-twelfth-record-kind-with-the-code-12.md` on a widened `Key`: "After the first
  deployment, the same widening takes a level raise."

Every golden constant of `crates/tod-core/src/records/form/tests.rs` is frozen from this commit: the table `GOLDENS` at each
kind's level, `LEVEL_1_GOLDENS`, the by-hand lists, the tables of the enums' variants, the kind codes, and the bytes of keys
and deliveries. A raise adds the goldens of the new level and moves the old ones to a frozen reader's table with their text
unedited. No test at one head sees the order of two commits, so the review of a change that touches this file holds the
rule.

## The task and the run of a trace entry stay required

Question OQ9 of issue #209 asked whether `task` and `run` of `TraceEntry` become options before this event. The lead
ruled on 22 December that both stay required, and this event takes effect with `TraceEntry` as it stands. The type texts
of both fields are sealed under the contract of the first milestone. The kernel builds an entry outside its tests in two
places, each through `TraceEntry::new`, which takes a task and a run. Work ahead of a task stands in its `Event` and in
the spool. A later change costs one level raise of `TraceEntry`.

## What stays as it is

The record store's layout moves by the steps of `36-layout-steps-under-user-version.md`, from an older layout that the binary
knows. The blob store and the spool have no such steps. The blob store requires layout 1 in the marker of its root at the
open and in each compartment's file at its first use, and the spool's open refuses every `user_version` but 1. A change of
either layout therefore says how a standing store moves and what a rollback finds. The level raise above is the rule of record bodies alone. Key bytes and the bytes
of index columns never change, as `34-the-rules-that-keep-stored-bytes-stable.md` has it.

## The texts this ends or narrows

Each quoted text keeps its bytes where it stands.

- `190-each-record-kind-has-its-own-stored-form-level.md`: the three clauses above, and "may change beside a decision
  entry until the end event, and are frozen from it". They are frozen.
- `34-the-rules-that-keep-stored-bytes-stable.md`: "The rules bind from the first store that outlives a test run, the
  first deployment's. Until then the level stays 1, and a golden changes only beside an entry of this file that says
  why." The rules bind from this commit.
- `174-one-stored-bit-on-the-task-turns-a-park-behind-a-settlement.md`: "no store outlives a test run yet, the binary
  crate opens none, and no entry of this directory records a deployment". The binary can make such a store. This entry
  records the event and no deployment that has run.
- `136-scope-gains-four-fields-in-its-level-1-shape.md`: "a field that a ticket adds to `Scope` before the first
  deployment stands behind the last field of the record's own". A field added from here on stands behind
  `schema_version`, as the rules that keep stored bytes stable have it.
- `70-scope-and-sourcecursor-gain-three-fields-with-defaults.md` and
  `70-the-join-with-ticket-136-places-paused-at-behind-state.md` give the same place rule, "a field that a ticket adds
  before the first deployment stands behind the last field of the record's own" and "a field added before the first
  deployment stands behind the last field of the record's own". It ends for every record.
- `205-each-error-a-verb-records-on-an-operation-has-a-class-and-a.md`: "until then a decision entry of a later ticket may
  rename a code or move a row's class, and says so". From this commit no code is renamed and no row moves.
- `225-the-compiled-in-engine-is-built-to-call-fdatasync.md`, of the page size of new record stores: "which waits with the
  delivery index's digest for one ticket ahead of the first deployment's store". `227-a-new-compartment-s-file-takes-512-byte-pages.md`
  says the same of the digest. Neither has landed. A store that the first deployment makes keeps its page size, and a change
  of the index of delivery ids then costs a new column and a layout step over its rows. One ticket ahead of this one
  settles both, or a recorded ruling closes it.
