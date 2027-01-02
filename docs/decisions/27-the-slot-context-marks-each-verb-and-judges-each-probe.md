# The slot context marks each verb and judges each probe
Area: Simulation rig

A role step sees one `SlotContext`. Its builder takes the slot, the run's shared parts (`Shared`: the world,
the engine, the run's count of applied commits, the fault words the run enables and the engine's sink for the
slot's decision records, `decide`) and the slot's workload
stream, and fills the slot through the world.

- **`call(verb, lease, run)`** marks the verb's start with its lease, hands the slot's kernel to `run` and marks
  the verb's end, through `Engine::start` and `Engine::end`. The context holds no copy of the verb or the lease
  in flight: the engine records both at the start mark and clears them at the end mark, since a context that
  kept a copy could not be read while a role step further up the stack borrows it. `run` makes the one kernel
  call that `verb` names, under `lease` where the verb is fenced; a panic inside `run` unwinds past the end mark
  to the engine, which reports the case's `panic`. `call` panics where a lease marks a verb that is not fenced
  or a fenced verb (`commit_step`, `register_wait`, `request_effect`, `dispatch`) carries none.
- **`probe(source)`** is `call`'s form for `intake_health`, and `call` refuses that verb. It reads the run's
  count of applied commits and the store's time before and after the kernel's call; the probe is judged where
  neither moved. The end mark carries the answer with that fact, the verb carries the source, and the probe
  returns the fact to the role step. This is the one place that decides it; the engine and the probe step read
  it. A probe whose call returns an error carries no answer in its end mark.
- **Reads.** The world, through the host handle and the adapters' histories, the store's time and the slot's
  own clock reading.
- **The stream.** One of the run's seeded streams, a value of the core's generator type that the builder passes
  in; `draw(bound)` goes through `seed::below`. `draw`, `pick` and `decide` take the context mutably, so a hold,
  which sees the context by shared reference, neither draws nor records.
- **Phase and words.** The phase (`Fault` or `Liveness`), which the engine sets; `enabled(word)` holds in the
  fault phase for a word the run enables. `changed(word)` reports a word whose role action changed an event, and
  the engine takes the reported words with `take_changed` for the fault plan.
- **Counters.** `count(name)` raises a counter by name, which the engine folds into the report's witness counts.
- **Memory.** An attempt is keyed by an action name, which carries its role, and two plan ordinals. A role step
  holds an attempt that changed nothing there with the state it saw: the run's applied commits, the store's
  time, the count of pushes and the phase. The attempt is not made again while that state holds, and runs again once any part of it moves, whichever
  slot moved it. The phase stands in the state so that an attempt a fault defeated runs again in the liveness
  phase.
- **The applied count.** A shared counter that the builder passes in and the engine raises. The probe step reads
  it, never a snapshot, to tell whether anything changed since its last probe.
- **The lease value.** The run step keeps one lease value in the context.
- **A refill.** `refill(offset)` fills the slot again: a new worker with a new id over the same store, which
  continues the slot's stream and keeps its counters and reported words, with no lease value and an empty
  memory, since a fresh worker knows only what the store holds.
- **`Send`.** The world, the shared parts, the context, a start mark and the pump step are `Send`, pinned by a
  unit test, so the engine may own them.
