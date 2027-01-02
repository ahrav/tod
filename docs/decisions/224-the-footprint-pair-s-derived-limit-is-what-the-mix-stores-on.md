# The footprint pair's derived limit is what the mix stores once
Area: Measures

This entry applies "A derived limit stands beside each hardware measure; close is within 10 percent, and a term
reads owed or infeasible" (`224-a-derived-limit-stands-beside-each-hardware-measure-close-is.md`) to the footprint
pair, `bytes_per_event` and `hot_bytes`, from the section "Subject 3: the footprint pair" of the
specification #213. A rung is a row of that specification's ladder table and F1 to F8 are its terms of this
subject; this entry holds neither table. The derived limit below is the rule entry's derived limit and no measured
limit of the build plan's sealed segments. The footprint pair reads `owed`.

## What bounds it

No part of the hardware bounds the footprint pair. Its resource is the bytes the mix must hold.

## The mix and its counts

The footprint driver of `crates/tod/src/footprint.rs` takes the fixed mix of `crates/tod/src/mix.rs` in: 100,000
events with 75,000 distinct payloads, in chunks of 30, each payload put before its chunk's commit. The distinct
payloads hold 307,200,000 bytes, the constant `DISTINCT_BYTES` of `crates/tod/src/mix.rs`. `hot_bytes` sums the
allocated bytes of every file under the two store directories, and `bytes_per_event` is that sum over 100,000.

The bytes of event and cursor bodies are those of the records' stored form, as counted at `140dd3a`; no file holds
them as constants. Tickets #190 and #206 have since landed on the default branch. Each lengthens every stored
event, #206 by 7 bytes, so at the default branch the event bodies hold more bytes than this entry counts, and each
figure of this entry that rests on them differs, the limit's sum and the stair's sum below among them.

## The three bounds

- **Physical lower bound:** 17,559,938 bytes for the payloads, the information they hold for a coder that knows the
  mix's tables and not its draws. It is compared with no threshold: the build plan places compression in its sealed
  segments, behind an entry condition.
- **Derived limit, a floor:** 325,899,272 bytes, 3,258.99272 an event: what the mix stores once, each byte as it
  is. The payloads are stored once ("A repeated payload is stored once"), and beside them stand the event bodies
  and the cursor bodies:

  307,200,000 + 18,698,768 + 504 = 325,899,272

  Every key beyond these bytes is derived from bytes already counted and can be rebuilt, so no key is in the limit.
- **Best measured implementation:** a reading, 381,243,392 bytes, of the bench's own layout; no other whole layout
  was built.

## The stair

The stair beside the limit is the layout that keeps each index key at full width: the limit, the 32-byte content
hash of each of the 75,000 distinct payloads (2,400,000 bytes) and one copy of each key of an indexed read
(8,598,768 bytes):

325,899,272 + 2,400,000 + 8,598,768 = 336,898,040

It stands at 1.034 times the limit, and a correct layout can read under it. A sender chooses delivery ids, so an
index over a 16-byte digest of the delivery id adds 1,600,000 bytes of digests to the limit's figure, and 3,300,000
bytes with the row key that each entry carries.

## The reading

The bench, on a host of the hardware class: `hot_bytes` 381,243,392 bytes and `bytes_per_event` 3,812.43392 bytes
an event, the same in each of five runs at seed 0 at `ee1c63a`. The bench's own layout is also the best measured
one. This reading predates tickets #190 and #206; the later readings stand in "An event of the fixed mix holds
delivered_by" (`190-an-event-of-the-fixed-mix-holds-delivered-by.md`) and "Intake stamps the intake connection on
every event" (`206-intake-stamps-the-intake-connection-on-every-event.md`).

## The distance

381,243,392 / 325,899,272 = 1.170. Close would be 358,489,199 bytes or less, 3,584.89 an event. Against the derived
limit the footprint pair reads `owed`; the stair judges no word. The distance opens at the rungs of terms F1 to F7,
the byte rungs: the engine's pages and framing, the blob adapter, and the record adapter's keys.
