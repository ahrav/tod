# The wrappers pass a commit's fences to the engine
Area: Simulation rig

Row 13's witness asks whether the transaction that a commit answered `Conflict` carried the fence of the lease's
task and token, and the rig's store wrapper reads the transaction it forwards. `ports::Call` gains a field,
`fences`, which holds a commit's fence guards in the transaction's order and is empty on every other call;
`Call::commit(&transaction)` builds a commit's call from its put keys and its fences, and the wrappers and their
unit tests build every commit call through it.

The wrapped ports' conformance test also runs `destination::conformance_shared` over two handles of one
destination, slot 0 over the family's first worker and slot 1 over its second, as the wrappers' test rig wires
them, with run id 3, which no other suite call of the test takes. The shared suite races threads on each handle,
and the scripted engine's locks, taken by `ports::hold`, panic on a second holder by design, so these two handles
run under an engine of the test's own that grants `Proceed` and takes no lock.
