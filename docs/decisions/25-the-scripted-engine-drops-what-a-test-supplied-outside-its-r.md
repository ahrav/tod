# The scripted engine drops what a test supplied outside its registry locks and under `active`
Area: Simulation rig

The scripted engine of the wrappers' tests drops a step, a watch or a closure that a test supplied at five
points, and a script whose one capture's `Drop` calls a wrapper or the engine's own registration methods is
safe at each. The engine isolates each script it drops: one step, one watcher handle, one refused closure. Two
captures of one closure that both panic at their drop abort the test process, since the second panics during
the first one's unwind, so a test keeps one such capture to a closure:

- `nest`, `grant` and `watch` drop a refused script after the guard of its map is released, then panic. From a
  watcher they run under `active`, so a capture's wrapper call panics once, before the refusal's own panic.
- `before` runs a step with every engine lock released, so the step's captures drop as a nested call does.
- `release` takes both guards, releases both, then drops each step and the watch in an unwind boundary of its
  own and resumes the first panic after the last drop. Under `active`, two captures in separate steps whose
  wrapper calls panic give one catchable panic.
- `after` runs the watcher in an unwind boundary and drops its handle while `active` is still held, then resumes
  the watcher's panic. A watcher that released itself leaves that handle as the last one, so its captures drop
  under the guard, and a wrapper call from them panics before it takes an ordinal, a step or a grant.
- `release` and `after` keep the first payload their boundaries catch and leak each later one, so a later
  payload whose own `Drop` panics starts no unwind outside a boundary, and every remaining step and the watch
  still drop in their own boundaries. The first payload drops wherever the caller of the resumed panic drops
  it. A callback that aborts the process, or a single destructor that panics inside its own unwind, ends the
  process as it does anywhere.
- The engine's own fields drop when its last handle goes, and a capture that reaches the engine through a slot's
  `Ports` holds a handle, so no capture of a dropping engine reaches it. Dropping the engine's last handle
  without `release` runs ordinary field destruction, with no boundary between scripts.

`unused` and `seen` copy what they read and drop no value a test supplied.
