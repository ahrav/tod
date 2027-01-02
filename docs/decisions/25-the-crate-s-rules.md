# The crate's rules
Area: Simulation rig

- `tod-sim` depends on `tod-core` and, from the world and slot unit on, on `tod-kernel`, and on nothing else.
  The library sets `doctest = false` and carries `#![forbid(unsafe_code)]`.
- The library lays down its whole module list at once, every module `pub`, one file for each, so units that
  stand side by side edit no common source file. A module that a later unit fills holds its inner doc comment
  alone until then. The library has no module named `sim`, `acceptance` or `bench`, the prefixes the grader
  filters graded cases by.
- One lock helper, `ports::hold`, takes every lock of the rig with `try_lock`, recovers a poisoned lock and
  panics with the lock's name where the lock is held: on the rig's one thread a held lock is a defect of the
  rig. No `.lock()` call stands in `crates/tod-sim/src`. No lock is held across `before`; the slot's dead flag
  and dead-call count are atomics.
- The rig has no `Drop` impl and sets no panic hook; only the binary's `main` ends the process. The one
  `impl Drop` in `crates/tod-sim/src` is `OnDrop`, a capture type of the wrappers' unit tests in the `cfg(test)`
  module of `ports.rs`: the scripted engine is `pub(crate)` under `cfg(test)`, so an integration test under
  `tests/` cannot reach it, and the rule concerns the rig's library code.
- The rig's source holds none of `HashMap`, `HashSet`, `thread_local`, `static mut`, `Instant`, `SystemTime`,
  `std::thread` and `set_hook`, so a run iterates ordered collections, starts no thread, keeps no mutable
  process-wide state and reads no host clock.
- Every item, field and type that another module or a later unit reads is `pub` in the unit that adds it. The
  scripted engine of the wrappers' tests stands under `cfg(test)` as `pub(crate)`, so the unit tests of later
  units inside the crate use it and write no second one; the integration tests under `tests/` reach the library
  alone.
- A draw below a bound, `seed::below`, is the remainder of a stream's next value, where a stream is one value of
  the core's seeded generator type. It takes one value of the stream on every call, for a bound of 1 too, so a
  stream's position after a decision is the same however many candidates stood.
