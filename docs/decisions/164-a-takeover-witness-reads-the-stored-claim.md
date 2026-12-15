# A takeover witness reads the stored claim
Area: Simulation rig

Decision 12 of the rig's specification (issue 17) names each row's witness as the correct kernel's outcome,
counted in one run at the step where the wrong kernel's violation would stand. Row 9 is a task `Done` that a
second worker claimed after its first holder crashed. Row 13 is episode 2: the other slot's claim applied and
the outer commit was answered `Fenced`. Both rows rest on a takeover, and a takeover is an outcome of the kernel
under test only where that kernel stored it. A takeover witness therefore reads the stored task behind the
applied claim and credits the takeover only where the task names the claiming worker as its lease holder, its
token stands above the token read just ahead of the claim, and its lease is live on the store's clock.

What the read adds: a witness row counts a schedule that the kernel under test reached in the sense the row
names. A claim that raises the token and keeps the old holder applies a commit and fences the old lease, and
the stored row gives the lease to the worker that lost it. Such a claim enters no takeover of row 9 and arms no
watch of row 13. The sweep of `tests/tasks.rs` asks rows 9 and 13 of the wait cases, so the counts it reads are
takeovers that the kernel under test stored.

This entry qualifies `28-the-engine-s-witness-counters.md`, which defines row 13 by the other slot's claim
applied inside the holder's outer commit and row 9 by a different worker's claim applied over the first
holder's, and leaves that entry's bytes as they are: an applied claim counts for those rows where the stored
task shows the grant. The decision panel did not confirm the decline of finding C15 of this ticket's first delta
round (two seats passed and one held), and the holding seat named this read.

The code of the read is the stack's. `engine::witness::grants` gives the one answer, and
`28-witnesses-count-the-commit-and-grant-that-took-effect.md` states it with the instant of the clock reading
and a fourth condition, a stored task that is `Running`. Both sites take their grant from it: the `first_claims`
and `taken_over` entries of row 9, and the watch that `claim_for` arms for row 13. Two rows of
`engine::tests::witness_table` are the controls: "a claim that raises the token and keeps the crashed first
holder" and "a nested claim that raises the token and keeps the old holder". With the holder comparison taken
out of `grants` in a scratch copy, the table fails in those two rows and in no other.

Measured with a scratch kernel whose claim raises the token and keeps the stored holder where the task holds
one, on the release binary's seven cases, one run a seed. On the engine of 762b29c, ahead of the read, that
kernel earns row 9 at seed 1 and `row13.register_wait`, `row13.request_effect` and `row13.dispatch` at the seeds
17, 25 and 33. On the engine with the read it earns none of the four. Over the seeds 0 to 63 it counts row 9 0
times where the reference kernel counts 70, `row13.register_wait` 0 where the reference kernel counts 7,
`row13.request_effect` 1 where it counts 7, and `row13.dispatch` 2 where it counts 5. With the holder comparison
taken out again, the same kernel counts 71, 7, 7 and 5. On the reference kernel the 448 report lines of those
seeds are byte-equal with the holder comparison and without it.

The limit of the read: it judges one claim by the row that claim stores. The three counts that remain, at the
seeds 31, 34 and 37, are claims by the worker that the stored row already named. The holder in flight had
claimed under the scratch kernel, which kept the other worker's name in the row. The other slot's nested claim
then stores its own name under a raised token and a live expiry, which is the row the reference kernel stores
for that claim, and the read takes it for a grant. The earlier claim of that run, the one that kept the old
holder, is no grant under the read.
