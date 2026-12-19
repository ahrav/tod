# The burst driver and the recovery driver mint their ids from a clock that moves
Area: Measures

The burst driver and the recovery driver hand the kernel a worker clock that moves one millisecond at each reading,
by the ruling `ask:bench-drivers-mint-from-a-moving-clock` of 19 December 2026, whose one ticket is #366. This entry
replaces no file.

## The change

`InMemoryClock` of `crates/tod-core/src/ports/clock.rs` has a second constructor, `InMemoryClock::ticking(start)`:
the reading starts at `start`, and each `now` call returns the current reading, then advances it by one
millisecond, saturating at the largest timestamp. So its first `now` call returns `start` and each later call one
millisecond more than the call before it. The type holds one more private field, the milliseconds that each `now` call
adds behind the value it returns: `InMemoryClock::new` sets it to 0 and `ticking` to 1. A clock from
`InMemoryClock::new` reads as before, and the sentence of
`6-a-worker-s-clock-and-its-entropy-are-counters-the-test-drive.md` on `InMemoryClock::new` stands.

`burst::on_disk` hands the kernel `InMemoryClock::ticking(now)`, where `now` is the host's time that it reads
once. `drive` of `crates/tod/src/recovery/disk.rs` builds one ticking clock at the store clock's first reading
`START` (1,800,000,000,000 ms) and puts it in the ports of both workers, the first worker and its successor. One
clock serves the two workers so that the successor's ids sort above the first worker's: with a ticking clock of its
own, the successor's first ids would hold the first worker's first milliseconds again. Each driver's store clock
stays as it was, and the leases, the takeover point and each age are read from it. Each driver's sizes, seeds,
delivery keys, checks and printed line stay as they were; the burst's delivery keys stay random, as a source may
send them. No line of the kernel, of a store or of the spool changes, and every other caller of
`InMemoryClock::new` keeps its clock.

Three homes for the ticking clock were weighed and not taken. A private type in the source of the package `tod`:
that crate holds no implementation of the clock port, and the in-memory adapters stand in the core. A type in the
host adapter's crate `crates/tod-host-os`: it is no clock of the host. A call of `advance` by a driver between
chunks: the ids inside one chunk would share a millisecond, which is not the ruled form. A second small type in
`clock.rs` with its own `impl Clock` was weighed against the constructor too; the constructor is the smaller
change, and a value typed `InMemoryClock` holds either form.

## What the three time measures read from now on

`burst_intake`, `oldest_pending_age` and `recovery_throughput` read a store whose ids arrive in the order of time,
as a served store's ids do, with the burst's delivery keys in no order. Before this change every id that the kernel
minted in one driver's run held one millisecond, so those ids sorted by their random bits and the record table and
each index took each new row at a random place among the keys of its kind. From this change's landing the measure
gate reads a pull request's base and its head under these drivers.

## The readings

The measure gate's five runs of each bench on the hardware class, this change's base `da761b47` against its last code
head `f0777ddb`:

| Measure | Base | Head | Word |
|---|---|---|---|
| `burst_intake` | 2711.875308 events/s | 2942.408293 events/s | better (8.5 percent) |
| `oldest_pending_age` | 0.688 s | 0.635 s | better (7.7 percent) |
| `recovery_throughput` | 396.011538 items/s | 395.122909 items/s | same (-0.2 percent) |

The gate read the three other measures `same`, each at one value on both sides: `bytes_per_event` 3828.57216
bytes, `hot_bytes` 382857216 bytes and `cost_per_accepted_report` 15.54 usd. No reading of the head against itself
was taken.

No line of the kernel, of a store or of the spool changed, so the two `better` readings are a change of what is
measured and no gain. The change takes no part of a term: each term of the burst pair and of recovery remains as
its subject's last entry states it. The counts of log frames and of checkpoints in those entries were read under
the still clock and are not read again here.

## The entries whose readings this change moves

"The burst pair's derived limit is 18 synced commits" (`224-the-burst-pair-s-derived-limit-is-18-synced-commits.md`):
its derived limit, 240,484 events/s and 0.008 s, its count of 18 synced commits and its stair stand. Its readings,
533.91 events/s and 3.529 s at `ee1c63a`, and its distances, 450 and 441, are those of the still clock, as are the
pair's latest readings in `226-a-chunk-s-new-payloads-are-stored-by-one-batch-put.md`: 2723.222031 events/s and
0.687 s at `62e00f98`, with the limit 88.3 times the reading and the age 85.9 times its limit. Under these drivers
the limit is 240,484 / 2942.408293 = 81.7 times the head's `burst_intake`, and the head's `oldest_pending_age` is
0.635 / 0.008 = 79.4 times its limit.

"Recovery's derived limit is 384 synced commits" (`224-recovery-s-derived-limit-is-384-synced-commits.md`): its
derived limit, 3,000 items/s, and its count of 384 stand. Its reading, 362.33 items/s at `ee1c63a`, and its
distance, 8.28, are those of the still clock, as are recovery's latest reading and distance in
`225-the-compiled-in-engine-is-built-to-call-fdatasync.md`: 399.580 items/s at `0cbc4c39`, 7.51. Under these
drivers the distance is 3,000 / 396.011538 = 7.58 at the base and 3,000 / 395.122909 = 7.59 at the head, and the gate
reads the measure `same`.

Both subjects keep the word `owed`. Every entry that this one names keeps its bytes.
