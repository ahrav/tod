# Recovery's derived limit is 384 synced commits
Area: Measures

This entry applies "A derived limit stands beside each hardware measure; close is within 10 percent, and a term
reads owed or infeasible" (`224-a-derived-limit-stands-beside-each-hardware-measure-close-is.md`) to recovery,
`recovery_throughput`, from the section "Subject 2: `recovery_throughput`" of the specification #213. A rung is a
row of that specification's ladder table and RT1 to RT6 are its terms of this subject; this entry holds neither
table. The derived limit below is the rule entry's derived limit and no measured limit of the build plan's sealed
segments. Recovery reads `owed`.

## What bounds it

The resource that bounds recovery is the volume's provisioned operations, one durable write at a time: 3,000
operations a second, on a host of the hardware class.

## The span and its counts

The workload and the span are those of `crates/tod/src/recovery.rs` with `crates/tod/src/recovery/disk.rs`. A first
worker claims 256 of 512 tasks, parks 128 and stops. The span is the successor's: for each of 384 items one
`claim`, one `wake_context` and one parking step, on one thread, over the record store on disk with every other
port in memory.

From the code and a system-call trace at `ee1c63a`, the span makes 768 record commits, each one synced transaction:
384 claims of 1 put, and 384 steps of 1 fence and 3 puts. It makes 784 `fsync` calls: those 768, 15 for 5
checkpoints and 1 for the log's directory. It writes 22,499,480 bytes to the log, 58,592 an item, for 393 bytes of
record bodies an item. No sync of the span grows the log.

The 393 bytes of record bodies an item, and the 150,912 bytes below, were read at `ee1c63a`. Ticket #174 has since
made a stored task one byte longer. Tickets #190 and #206 have since lengthened every stored event, #206 by 7
bytes, so the event that each parking step puts again holds more bytes than this entry counts. The derived limit
rests on no byte.

## The limit and the stair

**The necessary count, 384 synced commits,** is admitted by the build plan's statements alone. A step's one
transaction is durable when it returns ("Losing a worker or a host loses no work"). "One lease with a fencing token
per task" and "a holder that lost it cannot commit" ask that no token is granted twice, and no sentence asks that a
claim is durable when it returns. Stepping down to it takes a fencing token that a restart cannot grant twice, so
that a claim's commit is covered by its step's sync. That changes a record's field, the kernel's grant and the
port's durability sentence; it is ruled as ruling 2 of the specification #213, given there under
`ask:c24-fencing-token-restart` on five conditions, as an increment of its own, outside the specification's four
pull requests.

**The stair beside the limit is 768 synced commits,** admitted by the record store port's sentence that a commit is
durable when it returns and by the kernel's token rule, as they stand. A grant is the stored token plus one, so a
claim lost to a power loss is granted again with the same value, and a holder that outlives the store's host would
pass the fence beside the new holder. A claim folded into its step is admitted at no stair: the lease would no
longer stand before the work it guards.

## The three bounds

- **Physical lower bound:** 384 device writes one after another and 384 x 393 = 150,912 bytes. No time is derivable
  from it.
- **Derived limit:** 3,000 items/s. 384 operations at 3,000 a second take 384 / 3,000 = 0.128 s, for 384 items. The
  bytes take 1.2 ms at 131,072,000 bytes a second. Rung 5 places the in-memory driver below the 0.128 s operation
  bound as well. At the stair the same arithmetic gives 384 x 3,000 / 768 = 1,500 items/s.
- **Best measured implementation:** among forms with the record store on disk, the SQLite driver at 768 synced
  commits. The bench and rung 6 measured the same implementation: their medians were 362.33 and 356.3 items/s,
  respectively. No form with the record store on disk and fewer syncs was run on the hardware class.

## The readings

Each reading stood on a host of the hardware class.

- The bench: `recovery_throughput` 362.33 items/s, the median of five runs at seed 0 at `ee1c63a`.
- Rung 6, the recovery driver over the SQLite store: 356.3 items/s (1.078 s for the span), a reading of the
  ladder's program at `ee1c63a`, the median of three passes.

## The distance

3,000 / 362.33 = 8.28, and 1,500 / 362.33 = 4.14 against the stair. Close would be 2,700 items/s or more. Against
the derived limit recovery reads `owed`; the stair judges no word. The distance opens at the rungs of terms RT1 and
RT2, rungs 6 and 4: one sync a claim, and a commit that writes many pages for few bytes.
