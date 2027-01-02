# A timeout that a worker's pass stores beside an unread answer fails the run
Area: Simulation rig

Entry 480 holds a due wait behind every delivery that stood unread at its deadline, and entry 771 holds it for one lease term
beside a source that its pass did not read. No clause of the rig asked for either. No line of the kernel, a port or an
adapter changes, no draw and no recorded decision joins, and each listed case keeps its digests.

1. *What the rig keeps.* `World::push` keeps, for each wait that an arrival names, the store's time at the first such push to
   each source. The store's clock never steps back, so no later push there stands ahead of it.
2. *The clause `timeout.unread`.* `slot::timeouts` reads each applied commit of a worker's pass, one reported as failed too,
   at the waits that the commit itself moves from `Open` to `TimedOut`. It fails where the time kept for the worker's source
   is below the deadline, no event with the wait's id is stored behind the commit, and the store's time there is ahead of the
   term's end: 30,000 ms past the deadline, the rig's own literal, or the last `Timestamp` where the sum passes it, as in
   entry 771. A commit at the end passes. Where a landed rule fails too, the run keeps that rule's name.
3. *The count.* Each timeout so read is one premise of `timeouts`. Over the kernel with entry 771 the three cases below pass
   at the seeds 0 to 9,999, with 7,541, 7,715 and 7,616 timeouts read. `each_wait_case_judges_the_functions_of_its_invariant`
   asks each of the three for a positive count at one or more of the seeds 0 to 63.
4. *The seed.* At the seeds 0 to 65,535 the clause fails 79 of the three cases' 196,608 runs over the kernel ahead of entry
   771, and none with it. Seed 3043, the first of the first case, enters `sim/seeds.txt`, and a searched test finds it.

**Why it is true of the three cases.** `sim::i6::a_worker_runs_the_plan_s_rows`, the same by pages of two and the case at the
restart bound have one source, and every answer that comes is pushed ahead of the wait's first due sight, or at its deadline
or behind it. So the position that the worker notes at a due sight covers each answer pushed ahead of the deadline. Each
completion has a delivery key of its own, so the take that reaches it stores an event that names its wait. The timeout stands
behind that take, or at the term's end or behind it. This is no claim about a kernel under every schedule.

**The sentences that end.** In entries 465 and 467: "A clause on a timeout stored beside an unread answer waits for the
decision panel's words, asked on a built clause and its rows with the worker role's ticket." In entry 473: "The clause now
waits with the rig's rule on a due wait." and "The witness of a timeout stored beside an unread answer waits with the rig's
rule on a due wait." Now the clause stands here, and it is that witness.

**Limits.** The first five touch no promise: each follows from ticket 772's conditions or its list of what is out of scope.
- An answer pushed in the very millisecond of the deadline is not judged, since milliseconds do not tell which came first.
- A timeout that a role stores outside a pass is not judged, since that role never looked at the intake. No cancel is judged.
- A timeout that the kernel read inside the term and committed behind a clock move past its end passes.
- A timeout whose answer only a peer's source gives passes. Entry 480 permits it.
- A right timeout fails where the answer repeats the source and the delivery key of a stored event of another wait or of none,
  since the take stores nothing for a repeat. The same key at another source is no repeat, and the three cases hold none.
- At a deadline less than 30,000 ms ahead of the last `Timestamp` a timeout at that last one passes, as entry 771 has it. This
  does not keep ticket 772's "less than 30,000 ms past the deadline". The rig's store starts at 45,001.
