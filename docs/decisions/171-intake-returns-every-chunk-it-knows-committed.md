# `intake` returns every chunk it knows committed
Area: Kernel verbs

`intake` takes up to `max` arrivals in chunks of at most `COMMIT_BOUND`, one read, one commit and one
acknowledgement a chunk. Before this entry a call that met an error in a later chunk returned the error alone,
and the ids its earlier chunks stored reached no caller. This entry states what a call returns, what each answer
tells the host, and why the chunk's commit keeps its check of found events. The rustdoc of `Kernel::intake` in
`crates/tod-kernel/src/intake/mod.rs` names this entry for the contract below.

**The sentences it revises.** Each stands as it landed and is read with this entry:

- in `7-six-asserted-refusals-and-notbuilt.md`, the row "`SourceUnreadable`: `intake`, when a read of the source
  fails; chunks committed earlier in the call stay": the call answers `SourceUnreadable` only where no earlier
  chunk of it stored an event or counted a duplicate, and otherwise answers `Ok` with those chunks;
- in `11-the-reference-kernel-s-verb-bodies.md`, "`intake` stores a failed read unless the cursor holds newer
  evidence and returns `SourceUnreadable`": the storing stands, and the answer follows rules 1 and 2 below;
- in `27-the-role-core-s-error-classes-come-from-the-reference-kernel.md`, the sentence that "an `intake` of
  several chunks can return `OutOfRange` after an earlier chunk committed": such a call returns `Ok` with the
  committed chunks, and `OutOfRange` is the answer of a call that consumed no delivery;
- in `66-a-failure-bundle-s-form-1-its-error-and-its-arrival.md`, the sentences on a failed second read, which
  "shows the first chunk stored and acknowledged beside the stored failure", and on a lost acknowledgement, "so
  the call answers `Unavailable`": the stored state stands, and both calls answer `Ok` with the committed chunk;
- the contract's sentence (#1) that `intake` "returns `SourceUnreadable`", and the kernel's crate doc, which now
  says that `intake` returns every chunk it knows was committed.

## The return rule

1. A call that consumed a delivery returns `Ok` with every chunk whose commit answered `Ok` to it, whatever error
   ends the call: a contended commit, an unavailable store, a failed acknowledgement, a failed read, a refused
   arrival. A call consumed a delivery where such a chunk stored an event or counted a duplicate.
2. An error is the answer of a call that knows of no delivery it consumed. The next call starts after the stored
   position, so while the fault lasts it answers that error with nothing consumed. Two endings stand outside this.
   A failing acknowledgement is an error only for a call that consumes nothing. A commit that answered
   `Unavailable` and did apply is returned by no call: the next call reads behind it, and its ids come from
   `pending_events`. The stored state behind such a commit equals that of a call killed behind its commit.
3. A chunk whose commit applied and whose acknowledgement failed is in the call's answer. The next call on the
   source whose chunk commits, an empty chunk included, acknowledges through the stored position.

The loop folds each chunk into the outcome between the chunk's commit and its acknowledgement, and on an error
returns `Ok` where the outcome holds a stored id or a duplicate, and the error otherwise. Every error of a chunk
leaves the loop at one place. No port call, commit or stored row changes for any schedule; only the returned
value does. Each error still ends the call where it ended it before this entry.

## What an answer names

Each id in `stored` is an event this call committed, and `position` is the end of the last chunk the call knows
committed. An `Ok` no longer shows a source acknowledged through `position` or a cursor with no stored failure.
An `Ok` that consumed fewer than `max` does not show the source drained; only an `Ok` with no stored id and no
duplicate, of a call with `max` of 1 or more, does. The caller's loop calls until that empty `Ok` or an `Err`. A
duplicate names no id, and `pending_events` is the way to an event the host does not hold.

`IntakeOutcome.duplicates` now counts the deliveries of the chunks the call knows committed. Its rustdoc in the
core's verbs file, which counts the deliveries the call consumed, stays as it is for #49, the open follow-up that
corrects the contract's rustdoc against the code.

| Answer | Class | What the caller does |
|---|---|---|
| `Ok` that consumed a delivery | each id is committed; the call may have ended early | call again |
| `Ok` with no stored id and no duplicate | an empty read was committed and acknowledged | the source was drained at that read |
| `Err(Contended)`, `Err(SourceUnreadable)` | known not applied; a failed read is stored on the cursor unless the cursor holds newer evidence | retry |
| `Err(TooLarge)` | refused on its merits | stop until the refused delivery leaves the source's next read |
| `Err(NotFound)` | no cursor | register the source |
| `Err(OutOfRange)` | this worker's clock; no record stored | another worker |
| `Err(Unavailable)` | unknown: a chunk may be stored, or an acknowledgement failed | read the pending ids, then retry |

The rustdoc of `intake` names this entry for the table and for the paragraph above it, which stand here because
the rustdoc could not hold them without a lint mark.

## What the host holds after each ending

- **`Ok` that consumed a delivery.** The host holds every id the call committed. Where the call ended early, the
  next call starts after the stored position and gives the rest or the fault again.
- **`Ok` behind a failed acknowledgement.** The cursor's position stands ahead of the acknowledged one. Rule 3's
  repair rests on the stored position: the next chunk that commits, an empty one included, acknowledges through
  it.
- **`Err(SourceUnreadable)`.** The failure on the cursor resolves it: `intake_health` reads `Unreadable` with the
  failure, and the next call reads the source again. The ids of earlier calls reached their callers.
- **`Err(Contended)`, `Err(TooLarge)`, `Err(NotFound)`, `Err(OutOfRange)`.** The call stored no event; the host
  holds what earlier calls returned.
- **`Err(Unavailable)`.** A chunk's commit may have applied, or an acknowledgement of a call that consumed nothing
  failed. The pending read resolves the first: it lists every stored pending event of the source. The next
  committing chunk's acknowledgement resolves the second.
- **A call killed between a chunk's commit and its return.** The pending read lists the stored events, and
  `intake_health`'s pending count and oldest pending time show that some stand.

So after every ending, a kill included, the host holds or can read the id of every stored pending event.

## The chunk's commit keeps its check of found events

This part completes the sentence of `56-two-general-indexed-reads-and-eight-index-entries.md` "The chunk's commit
checks each event those reads found at the version its read returned". A disputed review finding asked that the
check be removed, by two claims.

The safety claim, that a lookup miss or a rekey stores one delivery as two events, does not hold under the
kernel's verbs: none changes an event's delivery id, and every commit that creates an event of a source puts that
source's cursor under the version read ahead of the lookups, so of two chunks whose lookups both missed one
conflicts. The liveness claim holds: a peer's put of a found event inside each of eight plans answers `Contended`,
and the next call takes the chunk's arrivals. A writer that is no kernel verb is outside the rule.

The check stays. Its removal waits for one of three facts: an `intake` that answers `Contended` beside binders in
a simulation seed or a gate run; a reading of `burst_intake` once its bench opens a kernel; or the record store
port's freeze with a rule on delivery ids. The verb test
`a_witness_moved_between_the_lookups_and_the_commit_refuses_the_chunk` and the graded case
`acceptance::p2::a_repeat_stores_nothing` hold the check as it stands.

## What was weighed

An error variant that carries the committed prefix, and a cause field on `IntakeOutcome`, were weighed against
the rule: a caller that passes the error on still loses the ids. A lost acknowledgement of a call's first chunk
answers `Ok`, as one of a later chunk does, so one condition gives one answer wherever it falls in the call.
