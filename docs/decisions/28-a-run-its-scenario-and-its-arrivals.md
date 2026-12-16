# A run, its scenario and its arrivals
Area: Simulation rig

`engine::run(scenario, case, seed, oracle)` returns the run's report. A `scenarios::Scenario` holds the slots
with their role steps, the fixture of the world, the arrivals with the conditions that hold them back, the
expected work and the fault profile. The engine expands the case and the seed into the run's streams, builds
the world with the `ports` sub-seed at `engine::STORE_START`, one millisecond above
`faults::MAX_CLOCK_OFFSET_MS`, so no scenario sets the store clock's start, and fills slot `n` at the offset the
fault plan draws, in slot order. Every run prints `tod-sim: case <case> seed <seed>` on standard error before its
first step.

An arrival (`scenarios::Push`) names its source by fixture ordinal and holds two functions of a
`scenarios::View`: its condition and its content. The view holds the world, through which they read the stored
records by the host handle, the fixture's subjects by ordinal and the world's log of pushes; the count of the
scenario's arrivals already pushed; and the start marks of the verbs in flight. The engine takes the content at
push time, since a later row's arrival may name a record that is stored only then. It pushes each held arrival
whose condition holds, in the scenario's order, before every pick of a slot, before every step of the liveness
phase and inside every `before`, so a push can fall inside a running verb. Each push goes through `World::push`, which logs it for the snapshot builder, and
is one trace record of kind `0x0301` with the arrival's ordinal.

Both functions only read the view: they push nothing, commit nothing, acknowledge nothing and move no clock. The
view hands them the world itself, whose methods can change it, so the rule binds the scenario's author and no
type enforces it; a change made there would stand outside the engine's counts and records. The view's count of
pushes is the engine's own count of the scenario's arrivals it pushed, so a push made through `World::push` by a
role or a test leaves it unchanged.

`cases::all` joins the case lists of the three scenario files in the order `burst`, `tasks`, `waits`; each
file's `cases` returns an empty list until the units of the `burst` and `tasks` scenarios fill it.
