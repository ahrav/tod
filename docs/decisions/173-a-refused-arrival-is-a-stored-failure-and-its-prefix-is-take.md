# A refused arrival is a stored failure and its prefix is taken in
Area: Tasks, ledger and gate

An arrival too large to store, or too large once a task is bound to it, used to end its chunk of `intake` with
`TooLarge` before anything was recorded: the source stood still, `intake_health` showed no failure, and the
admissible arrivals read ahead of it were not stored. This entry states what `intake` does with such an
arrival now. The rustdoc of `Kernel::intake` in `crates/tod-kernel/src/intake/mod.rs` names this entry.

**The sentences it revises.** Each stands as it landed and is read with this entry:

- in `58-intake-admits-only-an-event-that-a-binder-can-bind.md`, "Intake refuses an unbound arrival whose stored
  event would pass `MAX_BODY_LEN` once a task is bound to it": intake refuses every new arrival whose event, as
  the chunk's commit would store it and with a task bound where it names none, would pass `MAX_BODY_LEN`. An
  arrival that names its task and is too large to store is refused by the same judge, where before the chunk's
  commit ended `Invalid` and the call answered `TooLarge`;
- in the same entry, the bullet "The refusal is `TooLarge` ...: the chunk commits nothing and the source is
  acknowledged no further": a refused arrival first in a read stores a failure on the cursor and answers
  `TooLarge`; the arrivals a read returns ahead of it are stored, acknowledged and returned, and the arrival
  stays at the source's position, so the source's later arrivals wait behind it;
- in `11-the-reference-kernel-s-verb-bodies.md`, "`intake` commits once for each chunk and once for a failed
  read" and "`intake` stores a failed read unless the cursor holds newer evidence": `intake` also commits once
  for a refused arrival first in a read, in the chunk's own plan under the cursor version that plan read, and
  a cursor that changed since makes the chunk plan again; an error of that commit returns in place of
  `TooLarge` as an error of a failed read's storing returns in place of `SourceUnreadable`;
- in `171-intake-returns-every-chunk-it-knows-committed.md`, "one read, one commit and one acknowledgement a
  chunk": a chunk whose read meets a refused arrival behind others reads again, narrowed, and a refused
  arrival first in a read makes one commit and no acknowledgement;
- in the same entry, the row of the table of answers for `Err(TooLarge)`, which this entry gives again below;
- in `27-the-role-core-s-error-classes-come-from-the-reference-kernel.md`, the row of `Contended`, "after its
  eight plans of one transaction each met `Conflict` or found their reads moved": a plan of an `intake` chunk
  that narrows the chunk's read counts among those eight, so `Contended` of `intake` can follow plans that met
  no peer's write;
- #53's gloss of `Unreadable` as a source whose "reads run and fail": `Unreadable` now also reads a source
  whose head delivery the kernel refused.

## The rules

1. **R6.** An arrival whose event, as the chunk's commit would store it and with a task bound where it names
   none, would pass `MAX_BODY_LEN` is refused ahead of the commit. A call whose read returns it first stores a
   failure of kind `Refused` on the source's cursor. Every other field of the cursor keeps its value, the
   position and the last good check among them, and `intake_health` reads `Unreadable` while the newer of the
   cursor's good check and stored failure is within `stale_after_ms`, and `Stale` after that, with the refusal
   still in `last_failure`.
2. **R7.** The `k` arrivals that a read returns ahead of a refused one are stored, acknowledged and returned by
   the call, and the next call meets the refused arrival first. `k` counts every arrival of the read ahead of
   the refused one: duplicates of stored keys and repeats of a key inside the read count with the new ones. A
   narrowed plan that reads the cursor at the version the narrowing plan read dates its events by the narrowing
   plan's store reading, taken behind the payload puts of the same arrivals, so every arrival ahead stays
   admitted. A conflict on a duplicate event leaves this date in place if the cursor version is unchanged.
   A short read commits and acknowledges the arrivals it returned. The next chunk reads at most the number
   still in the prefix and keeps its date if the cursor has the version written by this call. Once the prefix
   is exhausted, the next chunk takes a fresh reading. A plan that reads another cursor version judges by its own
   store reading, and an arrival ahead whose event fits the bound only at the earlier reading is refused by it:
   the plan narrows again or stores the refusal.
3. **R8.** The way past a refused arrival is stated and exercised where it is enforced: an adapter refuses at
   its own door what the kernel refuses, as the spool's `append` does. Behind a refused arrival the source's
   later arrivals get no event and no acknowledgement; a read returns them and consumes nothing.

## How the chunk does it

One judge stands where the test of unbound arrivals stood, behind the chunk's payload puts. It runs on each
arrival that is the first of its key in the read and whose delivery lookup missed, so no duplicate is judged. It
builds the event as the commit would store it and checks that its body fits with a task bound. Each subject
encodes in 16 bytes. After reserving the maximum lengths of the source, delivery key and event kind, plus 256
bytes for the remaining fields and length prefixes, an event whose subjects fit the remaining space needs no
extra encoding. Above that conservative threshold, the judge uses the stored encoder with a stand-in task
where the event names none. The encoder decides the exact boundary; an event at the limit is admitted.

- **A refused arrival first in the read (`k` of 0).** The chunk's plan commits the failure on the cursor,
  dated by the store reading that dates the chunk's events, under the cursor version the plan read ahead of
  the source, with every other field of the cursor as read, and the call answers `TooLarge`. A cursor that
  changed since that read, by a peer's chunk past the arrival or a peer's check or failure, makes the commit a
  conflict, and the chunk plans again from fresh reads of the cursor and the source, within its eight plans, with
  its read narrowed to one arrival. So the refusal is stored only beside the evidence it was judged against,
  and an answer `TooLarge` of the refused path leaves it stored. A plan behind such a conflict gives what its
  own reads give: `TooLarge` where the head is still refused, a committed chunk of the one arrival it read
  where a peer took the head (the call's next chunk reads at full width), a committed empty chunk where none
  stands behind it, or a failed read's `SourceUnreadable`. The call then ends by the return rule of
  `171-intake-returns-every-chunk-it-knows-committed.md`: `Err(TooLarge)` where it consumed nothing. The refused
  path makes no acknowledgement. An error of that commit, `Contended` from the chunk's eighth plan or
  `Unavailable`, takes the place of `TooLarge` in a call that consumed nothing, and changes no `Ok`. Each call
  that meets the refused arrival first stores the refusal again; where the store's clock has not moved, the
  stored record is equal and only the cursor's store version rises.
- **A read outside the port's contract.** A read that returns more arrivals than its bound, or a batch whose
  position stands behind the cursor's position, or at it with arrivals, answers `Unavailable` before any
  lookup, payload put or commit, as the kernel answers a port's other replies outside its contract. A read
  within the contract meets the check at no extra port call.
- **Arrivals ahead of a refused one (`k` of 1 or more).** The chunk narrows its read to `k` and plans again. The
  plan that narrows counts among the chunk's eight, and the width `k` holds for the later plans of the same
  chunk. Each page of the prefix commits before its acknowledgement. After the last page the call asks the
  lesser of `max` less what the call consumed and `COMMIT_BOUND`, and meets the refused arrival first. A call
  whose `max` equals `k` reads no refused arrival: it consumes the `k` deliveries, returns the new ids among
  them and counts the others as duplicates, and stores no failure; the next call stores it.
- **A call with `max` of 0.** A chunk that reads with a bound of 0 keeps a stored failure whose kind is
  `Refused` and whose detail is the text below, an adapter's failure of that kind and text included, and
  clears every other failure, as before. A successful chunk that reads with a bound of one arrival or more
  clears the stored failure as before. Such a chunk still commits a good check and acknowledges through the stored
  position, so it still repairs a lost acknowledgement.

## The detail text

The failure's detail is `the arrival is too large to store or to bind`, one private constant of the kernel,
public through `intake_health`; a graded case repeats the text and pins it. A stored failure with that detail,
written by the kernel, means that the source's first delivery after `intake_health`'s `position` is the refused
one. Any other `Refused` detail is an adapter's refused read, such as a read whose start lies past the
source's end. `intake_health` shows no origin of a failure, so an adapter's failed read of kind `Refused` with
the same text reads alike, and a chunk read with a bound of 0 keeps it as well. The kernel matches a stored
failure by this kind and text, so a change of the text leaves each refusal stored before the change to be
cleared by such a chunk. The text differs from every detail that an adapter's failed read carries in the
graded and sealed cases, in the in-memory intake and in the spool adapter, since a `Refused` failure with an
equal text would stay behind a call with `max` of 0 where a graded line and a sealed line assert that it
clears.

## Why the rule for a call with `max` of 0 reads the stored kind and text

`intake_health` reads `Unreadable` while a failure is stored and the cursor is not stale. Before this entry
every committed chunk cleared the stored failure, so a call with `max` of 0, which reads nothing, would erase
the refusal and show a stopped source as `Quiet` or `Busy`. The rule keeps the refusal there. It reads the
stored kind and text because no rule by kind alone can tell the kernel's refusal from an adapter's refused
read, and a new field of the cursor's failure would grow the public surface and a stored form beyond what this
increment's surface rule allows. If a read fails while the refusal stands, `intake` returns `SourceUnreadable`
when it has consumed nothing. When that failure is current, the cursor records the time of the failed read but
keeps the refusal reason: the adapter supplied no delivery that could establish that the head changed. A later
successful read of width zero can refresh the good check without reporting a blocked source as healthy. For a
cursor without this refusal, the adapter's error remains the stored reason.

## The way past a refused arrival

The way past is the adapter's door. `67-append-s-bounds-are-the-kernel-s.md` holds the spool's rule: `append`
refuses a payload past 1,048,576 bytes and an arrival of more than 65,280 subjects, so no arrival the spool
accepts is refused by the kernel; the spool's graded case `acceptance::p2::refusals_change_nothing` exercises
both bounds. A host verb that moves a source past a refused arrival waits for an adapter that can deliver one.
`TooLarge` of `intake` with the kernel's refusal stored on the cursor is final until the source's head delivery
changes, so a host that meets it goes back to polling `intake_health`. A `TooLarge` that leaves no refusal on
the cursor comes from a chunk commit the store found invalid for another cause, such as minted ids that collide;
the source is not stopped, and the host may call `intake` again. A refusal on the cursor does not show which
call stored it, and an adapter's failed read of kind `Refused` with the kernel's text reads alike.
`intake_health` reads the stored evidence and no source: it reads `Unreadable` with
the refusal and its time while the newer of the cursor's good check and stored failure is within
`stale_after_ms`, and `Stale` after that, with the refusal still in `last_failure`. A call with `max` of 0
refreshes the good check and keeps the refusal, and checks no delivery. A host learns that the head delivery
changed from outside the kernel, or from a later `intake` with `max` of 1 or more, which reads the head again:
it renews the refusal or clears it with a committed chunk. A failed read retains the refusal reason and
updates the time subject to the existing newer-evidence check. A read that returns the refused delivery
repeats the chunk's lookups, payload puts and commit.

## What else holds

- **No acknowledgement on the refused path.** A chunk whose first arrival is refused commits the refusal and
  makes no acknowledgement, and a failed read makes none. A lost acknowledgement of an earlier chunk is
  repaired by a call with `max` of 0 or by the next committed chunk of arrivals, as before, once that
  acknowledgement succeeds. The calls of a stopped source that meet the refused arrival first do not repair
  it.
- **The cursor's stored failure now covers a refusal.** The rustdoc of the cursor's `last_failure` field and
  of `IntakeFailure` in the core, which speak of a failed read, stay as they are for #49, the open follow-up
  that corrects the contract's rustdoc against the code.
- **Payloads.** The payload of a refused arrival, and of each new arrival read with it, may stand in the blob
  store with no record, as the payloads of a chunk whose commit fails always could.
- **The simulation's end-of-case predicate.** A simulation case that ends behind a refused arrival fails the
  core's `end_intake` predicate (I1.e) by design, since the refused delivery and those behind it have no
  stored event.
- **#149's sentence.** The specification of the stores' acknowledgements says: "The kernel's `intake` ends a
  call with `TooLarge` at an unbound arrival whose event would pass the body bound once a task is set." With
  this entry that holds for a refused arrival first in a read, which also stores the failure; with arrivals
  ahead of it the call answers `Ok` with them and the next call `TooLarge`.

## The row of the table of answers

The table of `171-intake-returns-every-chunk-it-knows-committed.md` gives `Err(TooLarge)` as "refused on its
merits" and its caller's act as "stop until the refused delivery leaves the source's next read". Its row now
reads:

| Answer | Class | What the caller does |
|---|---|---|
| `Err(TooLarge)` | the source's head delivery is refused, and the refusal is stored on the cursor; the arrivals ahead of it were committed by an earlier chunk, whose `Ok` returned them unless that answer was lost (a commit that answered `Unavailable` and applied, or a call killed behind its commit), and `pending_events` lists those still pending by `171-intake-returns-every-chunk-it-knows-committed.md`. A chunk commit that the store finds invalid for another cause, such as minted event ids that collide, also answers `TooLarge` and stores no refusal | read `intake_health`: where it holds the kernel's refusal, call `intake` with `max` of 1 or more once the source's head delivery may have changed, since `intake_health` reads no source; where it holds no refusal, call `intake` again |

`Err(Contended)` and `Err(Unavailable)` of the commit that stores the refusal stand in that table's rows for
those answers, and so does `Err(Unavailable)` of a read outside the port's contract.

## What was weighed

- **A plain pass of the arrival**, an acknowledgement past it with no stored event, breaks the core's intake
  predicates, which hold a stored event for each acknowledged delivery.
- **A kernel that reduces the arrival by itself**, by cutting subjects or the payload, shows no failure, so a
  stopped source would stay unseen, and a stored event would differ from its delivery.
- **A position for each arrival on the port's batch**, so the kernel could step over one arrival, changes the
  intake port's file, which the contract froze.
- **An acknowledgement on the refused path** waits for an adapter whose retention depends on it; none does
  today, and the next committed chunk or a call with `max` of 0 makes it.
- **The storing of a failed read for the refusal**, with the cursor version from a point read behind the
  judgment and the rule that a cursor with newer evidence keeps it: a peer's commit between that read and the
  storing commit left a refusal on a cursor that a peer's chunk had moved past the refused arrival, where the
  arrival fit the bound at the peer's earlier store reading, or left a `TooLarge` with no refusal stored behind
  a peer's check with `max` of 0. The commit in the chunk's own plan stores the refusal beside the reads it was
  judged from, and makes one fewer point read.
- **A retry of the refusal's commit alone**, on a fresh read of the cursor with no new read of the source: it
  stores a judgment beside a cursor whose evidence moved since the judgment, and needs rules of its own for a
  peer's newer failure or check. The plan behind such a conflict reads the source again, narrowed to the head,
  so it costs one read, one lookup and one payload put.
