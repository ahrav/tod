# How each episode meets its trigger
Area: Simulation rig

An episode fires once, at the first port call that meets its trigger. Its trigger and its answer read no stream,
and the call still makes the three draws that every call makes. The seed alone selects the episode; a kernel that
makes more or fewer port calls shifts later draws and can change whether and when its trigger is met. The
episode's answer takes the call's place: a crash that the grant draw would have landed there is not granted and
draws no refill delay, and a drawn crash keeps back the crash of a pending episode 1 or 3, so the streams after
the call need not stand where a run without the episode leaves them. A trigger that the context does not meet
waits for a later call.

- **Episode 1** fires at a `deliver` whose verb in flight is `dispatch`, on a task the workload plan does not
  cancel, where a crash leaves a live slot. The grant is a crash, which counts toward the budget of three, and
  the slot is refilled after 4 steps of the loop. Its word is `crash`.
- **Episode 2** fires at a commit whose verb in flight is the digit's fenced verb, where the lease's token still
  equals the stored token of its task and the task is not `Cancelled`, and for `dispatch` only where the commit
  moves the operation from `Intended`. Elsewhere the store refuses anyway or the commit carries no fence. The
  trigger also waits where the commit writes nothing (its put list is empty), where the stored expiry plus one
  millisecond does not fit in a `u64`, and where the lease's token has no successor. The other slot is the lowest
  slot number that is not the caller's; where it is dead or on the stack, or the stack already holds three
  frames, the trigger waits. The answer moves the store clock one millisecond past the stored expiry where that
  is later than the reading, orders `Order::Claim` of the lease's task on the other slot, and grants `Proceed`,
  since a failing grant there would use the episode up with no `Fenced` answer. The engine runs the claim as a
  frame of the other slot; while it stands on the stack, its own calls draw and are answered plainly, with no
  fault and no nesting. The holder's own calls after the firing call draw and are answered plainly while the
  holder's frame stands on the stack, up to the next step of the loop; the first call whose stack lacks the
  holder, or the next step of the loop, ends that window. The claim moves the task's version, and the reference
  kernel lists its task-version check ahead of the fence: the outer commit of `register_wait` and of the mark of
  `dispatch` is answered `Conflict`, and the verb's retry ends at a commit answered `Fenced`; that of
  `request_effect` is answered `Fenced`, since its task put stands behind the fence. The witness of row 13 of
  decision 12 stands by the decision panel's ruling `c3-episode2-witness` of 11 December 2026 (hold, two seats of
  three): the other slot's claim applied inside the outer commit of the verb in flight; that commit was answered
  `Fenced`, or was answered `Conflict` on the lease's task while the transaction it carried holds the fence of
  the lease's task and token; where it was answered `Conflict`, the verb's attempt then ended with a commit
  answered `Fenced`; and no record difference of the stale holder applied in between. The row 13 counters of U7
  and U9 count that sequence, once for each of the three verbs. The plain answers to the holder's retry let it
  reach the commit answered `Fenced`. The episode alone does not show that the fence matters on a kernel that
  keeps the version guard: by the same ruling, the scratch wrong kernel of row 13 drops the task-version guard
  together with the fence. Its words are `delay` where the clock move lands, and `reorder`, which the engine
  lands through `land` once the claim changed an event.
- **Episode 3** fires at a call of a verb other than `claim` whose lease is its task's first and whose fence
  holds, where a crash leaves a live slot, the reading stands strictly before the stored expiry and the expiry
  plus one millisecond fits in a `u64`; at or past the expiry the trigger waits. While the episode holds the
  slot, a drawn clock move that would reach or pass the stored expiry changes nothing, so the clock reaches the
  expiry only after the refill. The grant is a crash; the slot then waits for the episode, not for a drawn delay.
  Once every other live slot idles, `between_steps` refills it and then moves the store clock one millisecond
  past the stored expiry, at a call that refills no other slot. It aims at no second crash. Its words are
  `crash`, and `delay` where the clock move lands.
- **Episode 4** fires at a `deliver` whose verb in flight is `dispatch`, on a task the workload plan cancels: the
  first such call is that task's first delivery. The grant is apply-and-fail, a lost answer with the write kept.
  Its word is `duplicate`.
