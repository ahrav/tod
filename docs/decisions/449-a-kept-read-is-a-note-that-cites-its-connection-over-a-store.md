# A kept read is a note that cites its connection over a stored form of version 1
Area: Stored form

Ticket 449 keeps a connector's complete answer, a cover of `Whole(Unstated)`, as a `Note` in the task's compartment
that cites the connection, over one blob that holds the answer's stored form. The source read and the declarations
stand in "The host's list holds each connector's declaration and one host function reads a source"
(`449-the-host-s-list-holds-each-connector-s-declaration-and-one-h.md`). The next ticket reads kept notes by this entry.

## The keep

The keep runs behind the connector's call, in this order: the answer is complete; the one function is asked for the
bytes with `Use::Keep`; the probe finds the first free position; the blob is put; the note is committed. It stores one
projection of the answer, by the declaration: the answer whole under `Durable`, the notice under `ReferenceOnly`, and
nothing under `Transient`, where the `Withheld` of the one function ends the keep before any put. Under
`ReferenceOnly` the notice is built with no byte of the content at hand. An answer that is not complete (a part, a
stale view, a denial, an outage) is returned and not kept under any declaration. Each call is kept as at most one note:
the keep writes no second note for one call and updates no note.

- **The probe** reads presence alone, by key, through the kernel's private typed load: it reads no field of a found
  note, fetches no blob and hands nothing on. The test stores refuse a scan through a kernel handle, and the probe needs
  none.
- **Positions.** The keep takes the first position of 0 to 7 whose note key holds no row. The bound of eight for one
  task, connection and resource is the module's constant `POSITIONS`. At the bound the answer is returned and not kept,
  and nothing is put.
- **The blob** is put with the blob store's `put` in the task's compartment. It precedes the note's commit, so a failure
  between the two leaves a blob that no record names, as the trace write does. The keep reads the record store's clock
  for the note's creation time after the probe and before the put, so a failed clock read leaves no blob.
- **The note** is put alone in one commit under the guard `Fence(task, token)` of the read's lease and under
  `Expect::Absent`, as the standing note writers put. A lease lost ahead of that commit writes no note. A commit that
  meets a moved key ends the read in the kernel's error, with no second attempt.

## The kept note

| Field | Value |
|---|---|
| `id` | the derived id below |
| `subjects` | none |
| `sources` | `Key::Connection(id)` of the read's connection, alone |
| `body` | the `ContentHash` of the stored form's bytes |
| `scope`, `compartment` | the task's |
| `created_at` | the record store's clock as the keep reads it |

**The id** is `derive(NoteId::mint, "kept-read", task, field)` of the kernel's `entries` module, which this ticket makes
visible in the crate. The role text `kept-read` stands beside `host-run` and the five roles of the verbs' entries, and
the field is the caller's bytes: the connection id's text, the resource's text as the read asked it, and the position
as one byte, each as its length in 8 little-endian bytes and its bytes. The id's time part is the task id's. A later
run of the task therefore finds a kept note with no index, from the task, the connection, the resource and a position.
The case `the_ninth_answer_of_a_resource_is_returned_and_not_kept` derives the ids of positions 0 to 7 by this framing
through the core's `ContentHash::of` over the joined input and reads that the keep takes them in that order.

The alert id's and the call note id's digest inputs open with `01` and a first field of one byte, a kind code, so their
bytes 1 to 8 are `01 00 00 00 00 00 00 00`. Every input of `derive` opens with `01` and its role text of two bytes or
more, `kept-read` among them, so no input of one framing equals an input of the other. Each role text of `derive` names
one kind of id.

The known answer, the unit case `connectors::tests::a_kept_note_id_has_a_known_answer`: for the task id
`TaskId::mint(1_800_000_000_000 ms, 0x7a5c)` (`01a3185c500000000000000000007a5c`), the connection `tracker`, the
resource `deploys` + line end + `api` and the position 3, the id is `01a3185c5000e181782e0a63196ba75a`. Its digest
input is the 93 bytes `01`; `09 00 00 00 00 00 00 00` and `kept-read`; `10 00 00 00 00 00 00 00` and the task id's 16
bytes; `2b 00 00 00 00 00 00 00` and the field's 43 bytes, which are `07 00 00 00 00 00 00 00` and `tracker`,
`0b 00 00 00 00 00 00 00` and `deploys` `0a` `api`, and `01 00 00 00 00 00 00 00` and `03`. The id keeps the task id's
first six bytes and bytes 6 to 15 of the BLAKE3 digest of that input; a program apart from the kernel, over the
`blake3` crate and this framing written out by hand, gives the same id.

**A note's kind is told by its id.** This adds to that rule of "`Sandbox` and `Compute` join the wiring, and a call
note's id is derived" (`81-sandbox-and-compute-join-the-wiring-and-a-call-note-s-id-is.md`): a note found at the
kept-read id of a task, a connection, a resource and a position is that read's kept note. It is the third derived note
id, beside the alert's and the call note's.

## The stored form, version 1

The stored form is one blob of the task's compartment, written by hand in the kernel's module, since the kernel
depends on the core alone and `Content` derives no serde trait. Its lines, in order:

1. The version line `tod kept read v1`, which names the form and its number.
2. The form word: `answer` for a kept answer, `notice` for a kept notice.
3. `observed ` and the connector's observation time in decimal milliseconds.
4. `freshness unstated`. Only a complete answer is kept, so this is the one freshness line of version 1.
5. `window ` and the window's `from` and `to` in decimal milliseconds, with one space between, or `window none` for an
   answer that states no window. The window is half-open, `[from, to)`, with `from` before `to`.
6. `reference `, the reference's length in bytes in decimal, one space, and the reference's bytes (1 to 2,048).
7. `revision `, the revision's length, one space and its bytes (1 to 256), or `revision none`.
8. For a kept answer alone, the content's bytes, last, with no line end of their own.

Each line from 1 to 7 ends with one line end (`0a`). The lines of closed alphabets come first, and each text of a
source stands behind its byte length, so a line end or a space inside the reference or the revision moves no later
field. Each value has one spelling, so the bytes are a function of the values. A kept answer's content runs from the
byte after the revision line to the end of the blob. The notice holds no content, no digest, no length and no word that
tells an empty result from one with content.

A kept answer: a read of `runbooks/api` over `[2000000, 2000600)`, observed at 2000500, with the revision
`scripted@2` and the content `api 503 since deploy d41 tok-5e1f`, is stored as these bytes, each line here ending with
one line end but the last:

```text
tod kept read v1
answer
observed 2000500
freshness unstated
window 2000000 2000600
reference 12 runbooks/api
revision 10 scripted@2
api 503 since deploy d41 tok-5e1f
```

A kept notice: a read of `runbooks/api` + line end + `prod` over the same window, observed at 2000500, with the revision
`scripted@1`, is stored as these bytes, each line here ending with one line end, the line end inside the reference
among them:

```text
tod kept read v1
notice
observed 2000500
freshness unstated
window 2000000 2000600
reference 17 runbooks/api
prod
revision 10 scripted@1
```

Two reads that differ in content alone store byte-equal notices. The cases `a_durable_read_keeps_the_answer_whole` and
`a_reference_only_read_keeps_the_notice_alone` of the kernel's `connectors` target hold these two examples as literals.
The version line and the form word are a reader's keys: a blob is a kept answer under `tod kept read v1` and `answer`
alone. The form words of version 1 are `answer` and `notice`. Version 1's bytes stay fixed for every blob written
under it, since no port deletes a blob: a change of a line, a word, their order or an alphabet is a form of a new
number, and a reader of a later version reads version 1 too. The case
`each_end_is_handed_through_and_only_a_complete_answer_is_kept` holds a third literal, an answer of no byte with
`window none` over a resource with a character of two bytes, whose length line counts bytes.

## The class of the change, and what three standing decisions gain

A note's sources gain a connection's key as a value, with no change of the note's level: `Key::Connection` stands since
the connection record kind, and the record store's suite already stores and reads back such a note on both record
stores (`mixed_kinds_land_together`). No record gains or loses a field and no record kind is added.

- "Connection is the thirteenth record kind with the code 13"
  (`192-connection-is-the-thirteenth-record-kind-with-the-code-13.md`) says that no writer of its change puts a
  connection's key in a note. From this ticket a writer does: the keep. A binary of form level 2 built before the
  connection record kind reads a kept note as damage (`InvalidValue`), and over the SQLite store that read quarantines
  the binary's handle, so such a binary is no rollback target for a store that holds a kept note.
- "What a verb puts: notes, trace entries and the spend row, and no Scope"
  (`79-what-a-verb-puts-notes-trace-entries-and-the-spend-row-and-n.md`) lists the kernel's writers of notes. A host
  function now puts one too: `Kernel::read_connector` puts the kept note, and puts no `Scope`.
- "The ids, the run and the payload of an entry a verb writes"
  (`205-the-ids-the-run-and-the-payload-of-an-entry-a-verb-writes.md`) calls `derive` a private helper of `entries`.
  It is now visible in the crate, with a second caller, the kept note's id, and a role text of its own, `kept-read`.
  Its framing and the known answers of `entries` stand unchanged.
