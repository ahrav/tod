# The fault plan answers at each port call, between steps and at each fill
Area: Simulation rig

`faults::FaultPlan` is a value the engine keeps behind its lock. It reads no store: at each port call of a live
slot the engine passes a `CallContext` of plain values (the call descriptor, the verb in flight, the lease of
that verb with its task's stored token, stored expiry and cancel state and whether it is the task's first holder,
whether the workload plan cancels the verb's task, whether a `dispatch` commit moves its operation from
`Intended`, the slots on the stack, the store clock's reading, and every stored lease expiry, wait deadline and
staleness bound). Its build reads the cohort and the episode digit from the raw seed and draws the rate on the
`fault` stream: index `below(fault, 3)` of 1/64, 1/16 and 1/4.

At one port call the answer holds, in its fixed order, a clock move, an order for a nested step and a grant. Each
is one draw, made also where it cannot land, and all three are drawn before any applies: the clock draw on
`clock`, then the order and the grant on `fault`. With `r` the rate's denominator:

- **Clock move**, `below(clock, 3r)`: a value `v` below 3 with `delay` enabled aims at one millisecond before
  (0), onto (1) or past (2) the earliest listed time after the reading; a listed time at or behind the reading is
  skipped. A target at or behind the reading changes nothing, so a move only raises the store clock. While
  episode 3 holds a slot, a drawn target at or past its stored expiry also changes nothing; the draw is still
  made and recorded with status 2.
- **Order**, `below(fault, r * slots)`: a value below the slot count with `reorder` enabled names that slot's
  next role step. An order that names a dead slot, a slot on the stack or the caller, or that comes with
  `MAX_DEPTH` (3) frames on the stack, changes nothing.
- **Grant**, `below(fault, 3r)`: a value below 3 names fail-before (`delay`), apply-and-fail (`duplicate`) or a
  crash (`crash`). A form whose word is enabled, that `Method::allows` admits for the method and, for a crash,
  that the crash rule admits, is the grant; any other value is `Proceed`. So no grant leaves the table of
  decision 1.

A drawn crash needs the profile's `drawn_crashes`, fewer than three crashes with the crash of a pending episode 1
or 3 kept back, and one live slot left beside a second one that such an episode still needs. It marks the slot
dead before any nested step of the call runs, so the next crash counts it, and then draws its refill delay, `1 +
below(fault, 8)` steps of the loop. The engine calls `between_steps` once between two steps of the loop; each
call counts the delay down, and the slot is refilled at the call that ends it. A missing entry of the idle slice,
and the entry of a slot that the same call refills, read as not idle. Timed refills come first, in slot order,
and episode 3's refill and its clock move follow them; the engine applies them at the top frame in list order. A
slot's clock offset at its fill is `below(clock, 5)` among 0, 10,000 ms behind, 10,000 ms ahead, 45,000 ms behind
and 45,000 ms ahead where `skew` is enabled, else 0: less and more than the lease term of 30,000 ms.
`MAX_CLOCK_OFFSET_MS` is 45,000, and the engine starts the store clock above it. `stop` ends the fault phase: it
refills every crashed slot, whose refills the engine applies at the top frame between two steps of the loop, and
every later answer is plain and draws nothing.

The landed words: a crash, a fail-before grant, a clock move that lands, a nonzero offset and an apply-and-fail
grant on `deliver` land their word when the plan answers; an apply-and-fail commit lands `duplicate` where the
engine's `outcome`, passed on from `Engine::after`, says it applied, and the slot's first outcome after the grant
is read as that commit's; the engine calls `land` with `reorder` for an ordered nested step, a role step or
episode 2's claim, that changed an event, and for each word a role step reports. A word whose fault changed
nothing stays out.

Each decision is a `Choice` for the trace, of a kind in U4's range: `0x0100` cohort, `0x0101` rate, `0x0102` the
selected episode's digit or 0, for the whole run; `0x0110` clock, `0x0111` order and `0x0112` grant at each call;
`0x0113` an episode that fired, with its number; `0x0114` the full target in milliseconds of a clock move that is
part of a call's answer, drawn or aimed, after the call's three values; `0x0120` a fill's offset in two's
complement; `0x0121` a crash's refill delay; `0x0122` a refill; `0x0123` episode 3's clock move; `0x0124` the
stop. A call's three values hold in bits 48 to 63 the status of what the plan did with the draw; whether its
fault changed an event follows the landed-words rule above (0 no fault drawn, its word off, or a call of episode
2's claim or of its holder after the firing call while its frame stands, up to the next step of the loop; 1 part
of the answer; 2 a decision that changed nothing; 3 an episode took the answer) and the draw in bits 0 to 47.

These kinds keep a layout of their own beside the candidates rule of
`25-a-run-is-named-by-commit-case-and-seed-and-its-digest-covers.md`. A call's three values hold a status with
the raw draw, since a draw is made also where no candidate stands and its status says whether it landed; the
draw's bound follows from the recorded rate and the run's slot count. The rate, the offset, the refill delay and
the clock targets record the value chosen.
