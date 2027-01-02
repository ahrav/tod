# A crash is fail-stop at the port layer
Area: Simulation rig

A crash grant sets the slot's dead flag. From then on each fallible port call of that slot returns the port's
unavailable error with no call on the adapter or the engine, the verb returns, its result is discarded, and the
slot ends. Its `Clock::now` still answers. The bound of 64 such calls turns a verb that retries without end into
a named failure, `dead-slot-bound`. A refill is a fresh `worker()` value, a fresh worker id and a fresh `Kernel`
over a fresh set of wrappers. The rig never calls `kill_after`, which refuses commits only and would let a dead
worker acknowledge and deliver.
