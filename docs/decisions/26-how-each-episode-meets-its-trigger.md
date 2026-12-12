# How each episode meets its trigger
Area: Simulation rig

An episode fires once, at the first port call that meets its trigger, and reads no stream. The call still makes
its three draws, so the streams stand where they would without the episode, and the episode's answer takes the
call's place: a kernel that makes one port call more meets the same episode. A trigger that the context does not
meet waits for a later call.

- **Episode 1** fires at a `deliver` whose verb in flight is `dispatch`, on a task the workload plan does not
  cancel, where a crash leaves a live slot. The grant is a crash, which counts toward the budget of three, and
  the slot is refilled after 4 steps of the loop. Its word is `crash`.
- **Episode 2** fires at a commit whose verb in flight is the digit's fenced verb, where the lease's token still
  equals the stored token of its task and the task is not `Cancelled`, and for `dispatch` only where the commit
  moves the operation from `Intended`. Elsewhere the store refuses anyway or the commit carries no fence. The
  other slot is the lowest slot number that is not the caller's; where it is dead or on the stack, or the stack
  already holds three frames, the trigger waits. The answer moves the store clock one millisecond past the stored expiry where that is later than the
  reading, orders `Order::Claim` of the lease's task on the other slot, and grants `Proceed`, since a failing
  grant there would use the episode up with no `Fenced` answer. The engine runs the claim as a frame of the other
  slot; while it stands on the stack, its own calls draw and are answered plainly, with no fault and no
  nesting, and the next step of the loop ends that window. Its words are `reorder`, and `delay` where
  the clock move lands.
- **Episode 3** fires at a call of a verb other than `claim` whose lease is its task's first and whose fence
  holds, where a crash leaves a live slot. The grant is a crash; the slot then waits for the episode, not for a
  drawn delay. Once every other live slot idles, `between_steps` refills it and then moves the store clock one
  millisecond past the stored expiry. It aims at no second crash. Its words are `crash`, and `delay` where the
  clock move lands.
- **Episode 4** fires at a `deliver` whose verb in flight is `dispatch`, on a task the workload plan cancels:
  the first such call is that task's first delivery. The grant is apply-and-fail, a lost answer with the write
  kept. Its word is `duplicate`.
