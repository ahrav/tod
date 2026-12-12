# The seed and the kill sweep
Area: Invariant tests

`TOD_SEED` is a decimal unsigned 64-bit value, 0 when unset; a set value that does not parse fails every case.
Each case draws its whole schedule, before its first run, from SplitMix64 started at the seed XOR the FNV-1a hash
of a label written in the case, with wrapping arithmetic, so a failure replays from the seed and the case name
alone and a case gives the same result under any filter. No schedule decision reads the entropy port, a minted id
or a clock. Each run builds fresh in-memory ports from the seed; fixture writes and setup verbs go through the
first handle and a kernel over it, which the run keeps alive.

A kill case runs once clean to count the commits `n` of its killable worker, then once for each kill point `k` in
`0..n`, for every seed: the seed varies the workload and leaves the kill points whole. The clean run asserts every
verb result, its end state and at least as many commits as writing verb calls. In a kill run the killable
worker's store handle refuses every commit after its first `k`; the worker stops at its first error, its results
stand unasserted, and the sweep asserts that the kill refused a commit. The case then chooses its branch from
what the observer reads and starts a fresh kernel. The handled-mark and two-workers cases keep the wait
correlation ids they planned in the fixture, so recovery of those ids from the store stays outside them. A kill
run's end state is compared by fixture keys with values written in the file. Every takeover goes through one
helper: where the task has a holder, the store's clock moves to at least one millisecond past the stored expiry,
and the successor claims.
The sweep covers every commit boundary the store's kill models, and choosing the branch by observation keeps the
file independent of how many commits a kernel makes.
