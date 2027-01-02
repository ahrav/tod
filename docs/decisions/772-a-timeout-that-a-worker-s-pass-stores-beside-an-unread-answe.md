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
   with the wait's id is stored behind the commit, and the store's time there is less than 30,000 ms, the rig's own literal,
   past the deadline. `Run::judge` joins it behind the landed rules on such a commit, so a change that fails one of those keeps
   that name.
3. *The count.* Each timeout so read is one premise of `timeouts`. Over the kernel with entry 771 the three cases below pass at
   the seeds 0 to 9,999, and there the clause read 7,541, 7,715 and 7,616 timeouts.

**Why it is true of the three cases.** `sim::i6::a_worker_runs_the_plan_s_rows`, the same by pages of two and the case at the
restart bound have one source, and every answer that comes is pushed ahead of the wait's first due sight, or at its deadline or
behind it. So the position that the worker notes, at that sight or a later one, covers each answer pushed ahead of the deadline.
The timeout then stands behind the take that stores the answer, or at the end of the term or behind it. This is no claim about a
kernel under every schedule.

**The seed.** Over the kernel ahead of entry 771 the clause fails 79 of the 196,608 lines of the three cases at the seeds 0 to
65,535, and over the kernel with it none. Seed 3043, the first that fails the first case, enters `sim/seeds.txt`, and
`no_pass_times_out_a_due_wait_beside_its_unread_answer_at_a_searched_seed` finds its schedule by a search.

**The sentences that end.** In entries 465 and 467: "A clause on a timeout stored beside an unread answer waits for the decision
panel's words, asked on a built clause and its rows with the worker role's ticket." In entry 473: "The clause now waits with the
rig's rule on a due wait." and "The witness of a timeout stored beside an unread answer waits with the rig's rule on a due wait."
Now the clause stands here, and it is that witness.

**Limits.** None touches a promise, since the clause changes nothing that the kernel does. It leaves unread an answer pushed in
the very millisecond of the deadline, since a time of milliseconds does not tell which came first; a timeout that a role stores
outside a pass, since that role never looked at the intake; a timeout that the kernel read inside the term and committed behind
a clock move past its end; and each cancel. It does not ask by which source an answer came, so it would also fail a timeout whose
answer only a peer's source gives. Each of the three cases has one worker and one source, so none holds such an answer.
