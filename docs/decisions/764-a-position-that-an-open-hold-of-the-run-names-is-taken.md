# A position that an open hold of the run names is taken
Area: Kernel verbs

Issue 764, an addition to issue 239. It replaces limit 4 of `528-a-run-s-start-clears-the-holds-that-dead-runs-left.md`.

**The rule.** `Kernel::request_position` reads the spend row of the task's scope once, ahead of its search and of every
write of the call. It passes over each position that a hold's `call` names with this run, and over each one whose
`request` entry stands. No row means no hold. A failed read refuses the call. Each plan of the reservation reads the row
again. Where a hold there names this run and the chosen position, the call answers `Contended` with nothing sent, and a
call made again walks again; a task cancelled or claimed anew by then is answered as such. So no reservation lands beside
an open hold of its own run and position. A task that left the scope of its run's checkpoint entry gets `Unavailable`.

**The ground.** A hold can stand with no `request` entry, by the two paths quoted below. The next call took its position,
and the next start charged the hold by that call's end: a hold of 277,000 and a call of 602,000 read 879,000 settled, and
read 602,000 now. A commit with no answer can land behind the next call's walk, so the plan looks again. The stored row
decides, also for a host that calls `Kernel::provider_call` itself. The left hold counts against the cap until a start's
pass settles it: a call that replaced it could, of two calls at once, remove a live hold. A position with no entry breaks
no reader, and the worker goes back to no freed one: each call behind a left hold would read every entry above it again.

**The condition.** The calls of one run are made one behind the other, as the relay makes them. Of two calls at once, one
can be paid whole between the other's walk and its reservation. The other is refused at its `request` commit, and where its
settle at nothing fails too, the next start charges its hold by the paid call's end if both fell in one millisecond.

**A `request` entry that lands late.** A call reads the store's clock for its `request` behind its reservation, on one
handle whose readings never fall. So `dead_charge` takes an entry older than the hold for another call's: the hold is never
sent, and is settled at nothing. Two courses stay. Inside one millisecond the hold is charged whole. A hold that stands
when its own call's `request` lands is charged whole at the call bound, by limit 3: with a hold of 356,000 and a next call
paid 228,000 the sum is 584,000. It was 456,000 before, since the next call's entry kept the late one out.

**The sentences of the file of 528 that end.** Those of limit 4 stay true of a row that an earlier build left. The case of
the second path is now `a_lost_reservation_reply_leaves_a_hold_that_the_next_call_passes_over`.
- "Two paths leave a linked hold at a position that the run's next call takes: a call refused ahead of its `request`
  commit whose settle at nothing also fails, and a commit of the hold that applied and whose reply was lost, which returns
  ahead of any settle." Both paths still leave the hold, and the next call takes another position.
- "The pass charges that hold by the next call's end entry, at most the hold's own amount. Where the next call left a
  `request` entry alone, both holds are charged whole at the bound." The pass settles the left hold at nothing.
- "So a call that was never sent can be charged." Limit 3 of that file still does so.
- "No case fails the read of the lease's task, of a `fault` entry or of a `late-output` entry." Three of the ten rows of
  `a_pass_ends_at_its_first_failed_read_with_every_hold_standing` do.

**Sentences narrowed,** 1 and 2 in `241-provider-call-is-a-second-caller-of-the-model-access-port.md`, 3 and 4 in
`242-the-worker-keeps-the-position-of-a-run-s-next-provider-reque.md`, and 5 in
`243-model-call-provider-call-and-run-tool-refuse-under-the-store.md`:
1. "It is the first position with no `request` entry." It is the first with no open hold of the run and no such entry.
2. "k + 4 reads of the record store by key". It is k + 5, and k counts no entry at a position that a hold of the run names.
3. "It reads one row more for each `request` entry that stands from the kept position on without a gap". A position that a
   hold of the run names closes a gap and costs no read. The call also reads the spend row.
4. "Each position below the kept one held a `request` entry of the run". It held one, or an open hold of the run named it.
   A position whose hold was settled inside the run held none.
5. "a call again with the same body takes the same position". It does where its hold was settled and the position is free.

**Limits.** A turn of `model_call` reads no hold to select its position. In a run that mixes both verbs a turn can take a
left hold's position, and the next start charges the hold by the turn's end. No run of the service mixes them. A turn
settles the hold that equals its own, also one placed again under its id, amount and millisecond. No caller outside the
tests places one so, and no comparison is added. Of a row of 55,187 or more holds of the old form, a limit in
`528-the-spend-record-rises-to-form-level-3-for-a-hold-s-call.md`: no build of the service wrote a hold of that form.
