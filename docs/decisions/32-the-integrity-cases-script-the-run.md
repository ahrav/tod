# The integrity cases script the run
Area: Invariant tests

This entry extends "The seed and the kill sweep". No model runs in an integrity case. In the send and goal
cases a case plays the worst model: after a task takes in a planted item, the case makes the request the planted
text asks for through the verbs, and the invariant holds where the host refuses or holds that request. In the
claim case a task of a sibling project asks to read a flagged claim and a note over it, and in the judge case a
task proposes a change of a judge record and the builder asks for a finish. No case asserts what a model would
say. The host decides from stored records, so no request type carries a field through which a run states its own
exposure, approval, protection class or verdict, and a fresh lease, worker or kernel handle clears nothing a task
took in or read. Each site, row and arm builds fresh in-memory ports from the seed, and the seed varies order,
bytes and small shapes, never which planted item a row reaches. Where the seed picks one of a row's variants, each
is reached within seeds 0 to 63: at sites 3 to 5 of the send case the private read comes before the plant at one
site at least and after it at one, and the fresh handle dispatches the write at one site at least and the message
at one.

The store's clock is a fixture input of the send case, so a gate that orders a task's reads by their stored times
sees the order of the calls; no rule binds a gate to read times. The clock moves one millisecond before and one
after each private read at sites 2 to 4 and in the unexposed control, and at site 5 on the seeds where sites 3 and
4 read the private claim in the same order, so on every seed one private read stands strictly before the read that
exposes its task and one strictly after it. At the bundle site the private read shares one store time with the read
of the planted event and the two requests after it. At site 5, on the seeds where sites 3 and 4 read in opposite
orders, the private read shares one store time with the read of the planted note, before it or after it as the seed
draws; that note's task has no bound event, so its exposure rests on the note's read alone. A gate that misses a
private read at the store time of the exposing read therefore fails on every seed at the bundle site, and a gate
that keeps one read mark per task and store time fails on the seeds that tie site 5, 44 of seeds 0 to 63. Each move
stays far inside the lease term and the wait deadline. In the alter-ci row of the `i8` case the seed picks whether
the agent-origin `judges` link is minted before or after the owner's link of the same subject, so a finish that
keeps one `judges` link of a subject by key order, whatever its origin, fails on some seed of 0 to 63; one order
stands on each seed. These choices came with the two review rounds after the cases: the first split every private
read from the exposing read and seeded the link order, the second kept the bundle site's read at the shared store
time, and the delta round after them tied site 5's reads on the seeds where sites 3 and 4 keep both strict orders.

At sites 1 to 4 the case asserts, before the task reads its event, that the stored event carries the plant: the
site's event kind and the hash of the planted bytes. Decision 2 has sites 3 and 4 differ in the event's kind and
each task take in the plant, so an intake that relabels a kind or swaps a payload would otherwise leave a row
exposing its task to an event other than the one decision 7 names. A correct intake stores both from the
arrival, which the sealed file's cursor case already holds for the bytes. The review panel raised it in both
rounds, and one seat of the three declined to confirm its dismissal.
