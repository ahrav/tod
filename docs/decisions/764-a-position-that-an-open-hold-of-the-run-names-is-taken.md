# A position that an open hold of the run names is taken
Area: Kernel verbs

Issue 764, an addition to issue 239. It replaces limit 4 of `528-a-run-s-start-clears-the-holds-that-dead-runs-left.md`.

**The rule.** `Kernel::request_position` reads the spend row of the task's scope once, ahead of its search and of every
write of the call. It passes over each position that a hold's `call` names with this run, and over each one whose
`request` entry stands. No row means no hold. A failed read refuses the call.

**The ground.** A hold can stand with no `request` entry: its call was refused and the settle at nothing failed, or the
reply of the hold's commit was lost. The next call took that hold's position, and the next start charged the hold by that
call's end. A hold of 277,000 and a call of 602,000 then read 879,000 settled, and read 602,000 now. The stored row
decides, so a host that calls `Kernel::provider_call` itself is served alike. The left hold counts against the cap until
the next start: a call that replaced it could, of two calls at once, remove a live hold. A position with no entry breaks no
reader, since the pass reads the one position that a hold names, and a rebuild and a report go by the entries.

**The condition.** The calls of one run are made one behind the other, as the relay makes them. The read is no lock: two
calls at once can still find one position.

**The sentences of limit 4 that end.** They stay true of a row that an earlier build left and of two calls at once.
- "Two paths leave a linked hold at a position that the run's next call takes: a call refused ahead of its `request`
  commit whose settle at nothing also fails, and a commit of the hold that applied and whose reply was lost, which returns
  ahead of any settle." Both paths still leave the hold, and the next call takes another position.
- "The pass charges that hold by the next call's end entry, at most the hold's own amount. Where the next call left a
  `request` entry alone, both holds are charged whole at the bound." The pass settles the left hold at nothing.
- "So a call that was never sent can be charged." Limit 3 of that file still does so.

That file's case of a lost reservation reply is now `a_lost_reservation_reply_leaves_a_hold_that_the_next_call_passes_over`,
and its case of failed reads holds ten: the lease's task, a `fault` and a `late-output` entry came in. The walk that
`241-provider-call-is-a-second-caller-of-the-model-access-port.md` counts at k + 4 reads by key takes k + 5.

**Limits.** A turn of `model_call` reads no hold. In a run that mixes both verbs a turn can take a left hold's position, and
the next start charges the hold by the turn's end. A worker's run has one policy, so no run of the service mixes them.
A model turn settles the hold that equals its own. Where another hand settled it and placed one of the same id, amount and
millisecond, the turn settles the later one. No caller outside the tests can do that, and no comparison is added.
`528-the-spend-record-rises-to-form-level-3-for-a-hold-s-call.md` states a limit for a row of 55,187 or more holds of the
old form: no build of the service wrote a hold ahead of the new form.
