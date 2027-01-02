# A timeout that a worker's pass stores beside an unread answer fails the run
Area: Simulation rig

`480-a-due-wait-is-timed-out-only-behind-every-delivery-that-stoo.md` holds a due wait behind every delivery that stood
unread at its deadline, and `771-a-due-wait-beside-an-unread-source-stays-open-for-one-lease.md` holds it for one lease term
beside a source that its pass did not read. No clause of the rig asked for either. No line of the kernel, a port or an adapter
changes, no draw and no recorded decision joins, and each listed case keeps its digests.

1. *What the rig keeps.* `World::push` keeps, for each wait that an arrival names, the store's time at the first such push. The
   store's clock never steps back, so no later push stands ahead of it.
2. *The clause `timeout.unread`.* `slot::timeouts` reads each applied commit of a worker's pass, one reported as failed too. At
   each wait that the commit moves from `Open` to `TimedOut` it fails where the kept time is below the wait's deadline, no event
   with the wait's id is stored behind the commit, and the store's time there is ahead of the term's end. That end is 30,000 ms,
   the rig's own literal, past the deadline, and where the sum passes the last millisecond of a `Timestamp` it is that
   millisecond, as in entry 771. A commit at the end passes. `Run::judge` joins the clause behind the landed rules on such a
   commit, so a change that fails one of those keeps that name.
3. *The count.* Each timeout so read is one premise of `timeouts`. Over the kernel with entry 771 the three cases below pass at
   the seeds 0 to 9,999, and there the clause read 7,541, 7,715 and 7,616 timeouts. The case
   `each_wait_case_judges_the_functions_of_its_invariant` asks each of the three for one at a seed of 64, so a rig that leaves a
   hired worker out of the clause fails it.

**Why it is true of the three cases.** `sim::i6::a_worker_runs_the_plan_s_rows`, the same by pages of two and the case at the
restart bound have one source, and every answer that comes is pushed ahead of the wait's first due sight, or at its deadline or
behind it. So the position that the worker notes, at that sight or a later one, covers each answer pushed ahead of the deadline.
Each completion has a delivery key of its own, so the take that reaches it stores an event that names its wait. The timeout then
stands behind that take, or at the end of the term or behind it. This is no claim about a kernel under every schedule.

**The seed.** Over the kernel ahead of entry 771 the clause fails 79 of the 196,608 lines of the three cases at the seeds 0 to
65,535, and over the kernel with it none. Seed 3043, the first that fails the first case, enters `sim/seeds.txt`, and
`no_pass_times_out_a_due_wait_beside_its_unread_answer_at_a_searched_seed` finds its schedule by a search: a pass whose read of
the source was refused gets the wait back on its page of due waits, inside the term and beside the unread answer.

**The sentences that end.** In entries 465 and 467: "A clause on a timeout stored beside an unread answer waits for the decision
panel's words, asked on a built clause and its rows with the worker role's ticket." In entry 473: "The clause now waits with the
rig's rule on a due wait." and "The witness of a timeout stored beside an unread answer waits with the rig's rule on a due wait."
Now the clause stands here, and it is that witness.

**Limits.** The clause changes nothing that the kernel does. The first five touch no promise: each follows from the conditions
that ticket 772 sets for the clause or from its list of what is out of scope.

- An answer pushed in the very millisecond of the deadline is not judged, since milliseconds do not tell which came first.
- A timeout that a role stores outside a pass is not judged, since that role never looked at the intake. No cancel is judged.
- A timeout that the kernel read inside the term and committed behind a clock move past its end passes.
- The clause does not ask which source gave an answer, so a peer's answer fails it too. Each of the three cases has one source.
- It also fails a right timeout where the answer repeats the delivery key of a stored event that names no wait: the take passes
  over the repeat, and no event names the wait. The three cases' own keys hold no such repeat.
- At a deadline less than 30,000 ms ahead of the last `Timestamp` the clause accepts a timeout at that last one, as the kernel
  does by entry 771. This does not keep ticket 772's "less than 30,000 ms past the deadline". The rig's store starts at 45,001.
