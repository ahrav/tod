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
  for a refused arrival first in a read, and stores it the way it stores a failed read; in the bullet on
  `intake`, the storing of a failed read covers a refused arrival with the same rule on newer evidence, and an
  error of that commit returns in place of `TooLarge` as it returns in place of `SourceUnreadable`;
- in `171-intake-returns-every-chunk-it-knows-committed.md`, the row of the table of answers for
  `Err(TooLarge)`, which this entry gives again below;
- #53's gloss of `Unreadable` as a source whose "reads run and fail": `Unreadable` now also reads a source
  whose head delivery the kernel refused.

## The rules

1. **R6.** An arrival whose event, as the chunk's commit would store it and with a task bound where it names
   none, would pass `MAX_BODY_LEN` is refused ahead of the commit. A call whose read returns it first stores a
   failure of kind `Refused` on the source's cursor. Every other field of the cursor keeps its value, the
   position and the last good check among them, and `intake_health` reads `Unreadable`.
2. **R7.** The `k` arrivals that a read returns ahead of a refused one are stored, acknowledged and returned by
   the call, and the next call meets the refused arrival first. `k` counts every arrival of the read ahead of
   the refused one: duplicates of stored keys and repeats of a key inside the read count with the new ones.
3. **R8.** The way past a refused arrival is stated and exercised where it is enforced: an adapter refuses at
   its own door what the kernel refuses, as the spool's `append` does. Behind a refused arrival the source's
   later arrivals get no event and no acknowledgement; a read returns them and consumes nothing.

## How the chunk does it

One judge stands where the test of unbound arrivals stood, behind the chunk's payload puts. It runs on each
arrival that is the first of its key in the read and whose delivery lookup missed, so no duplicate is judged. It
builds the event as the commit would store it, binds a stand-in task where the event names none, and encodes
it; it refuses and admits at the same byte as the test it replaces.

- **A refused arrival first in the read (`k` of 0).** The chunk's plan ends without a commit. It gives the
  failure, dated by the store reading that dates the chunk's events, the cursor version from one point read
  behind that reading, and the answer `TooLarge`. The storing of a failed read stores it as it stands, so a
  cursor that holds newer evidence keeps it. The call then ends by the return rule of
  `171-intake-returns-every-chunk-it-knows-committed.md`: `Err(TooLarge)` where it consumed nothing. The refused
  path makes no acknowledgement. An error of the storing commit, `Contended` from its eighth plan or
  `Unavailable`, takes the place of `TooLarge` in a call that consumed nothing, and changes no `Ok`. Each call
  that meets the refused arrival first stores the refusal again; where the store's clock has not moved, the
  stored record is equal and only the cursor's store version rises.
- **Arrivals ahead of a refused one (`k` of 1 or more).** The chunk narrows its read to `k` and plans again. The
  plan that narrows counts among the chunk's eight, and the width `k` holds for the later plans of the same
  chunk. The prefix commits as an ordinary chunk, with its acknowledgement. The next chunk of the call asks the
  lesser of `max` less what the call consumed and `COMMIT_BOUND`, and meets the refused arrival first. A call
  whose `max` equals `k` reads no refused arrival, returns the `k` ids and stores no failure; the next call
  stores it.
- **A call with `max` of 0.** A chunk that reads with a bound of 0 keeps a stored failure whose kind is
  `Refused` and whose detail is the text below, an adapter's failure of that kind and text included, and
  clears every other failure, as before. A chunk that reads with a bound of one arrival or more clears the
  stored failure as before. Such a chunk still commits a good check and acknowledges through the stored
  position, so it still repairs a lost acknowledgement.

## The detail text

The failure's detail is `the arrival is too large to store or to bind`, one private constant of the kernel,
public through `intake_health`; a graded case repeats the text and pins it. A stored failure with that detail
means that the source's first delivery after `intake_health`'s `position` is the refused one. Any other
`Refused` detail is an adapter's refused read, such as a read whose start lies past the source's end. The text
differs from every detail that an adapter's failed read carries in the graded and sealed cases, in the
in-memory intake and in the spool adapter, since a `Refused` failure with an equal text would stay behind a
call with `max` of 0 where a graded line and a sealed line assert that it clears.

## Why the rule for a call with `max` of 0 reads the stored kind and text

`intake_health` reads `Unreadable` while a failure is stored and the cursor is not stale. Before this entry
every committed chunk cleared the stored failure, so a call with `max` of 0, which reads nothing, would erase
the refusal and show a stopped source as `Quiet` or `Busy`. The rule keeps the refusal there. It reads the
stored kind and text because no rule by kind alone can tell the kernel's refusal from an adapter's refused
read, and a new field of the cursor's failure would grow the public surface and a stored form beyond what this
increment's surface rule allows. The comparison stands in the chunk's plan, where every committed chunk cleared
the stored failure before, and needs no new field.

## The way past a refused arrival

The way past is the adapter's door. `67-append-s-bounds-are-the-kernel-s.md` holds the spool's rule: `append`
refuses a payload past 1,048,576 bytes and an arrival of more than 65,280 subjects, so no arrival the spool
accepts is refused by the kernel; the spool's graded case `acceptance::p2::refusals_change_nothing` exercises
both bounds. A host verb that moves a source past a refused arrival waits for an adapter that can deliver one.
`TooLarge` of `intake` is final until the source's head delivery changes: a host that meets it goes back to
polling `intake_health`, which reads `Unreadable` with the refusal and its time.

## What else holds

- **No acknowledgement on the refused path.** A lost acknowledgement of an earlier chunk is repaired by a call
  with `max` of 0 or by the next committed chunk, as before. The calls of a stopped source that meet the
  refused arrival first do not repair it.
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
| `Err(TooLarge)` | the source's head delivery is refused; the refusal is stored on the cursor unless the cursor holds newer evidence, and the arrivals ahead of it reached an earlier `Ok` | poll `intake_health`, which reads `Unreadable` with the refusal, until the source's head delivery changes |

`Err(Contended)` and `Err(Unavailable)` of the commit that stores the refusal stand in that table's rows for
those answers.

## What was weighed

- **A plain pass of the arrival**, an acknowledgement past it with no stored event, breaks the core's intake
  predicates, which hold a stored event for each acknowledged delivery.
- **A kernel that reduces the arrival by itself**, by cutting subjects or the payload, shows no failure, so a
  stopped source would stay unseen, and a stored event would differ from its delivery.
- **A position for each arrival on the port's batch**, so the kernel could step over one arrival, changes the
  intake port's file, which the contract froze.
- **An acknowledgement on the refused path** waits for an adapter whose retention depends on it; none does
  today, and the next committed chunk or a call with `max` of 0 makes it.
