# The eval rig's home and its serde_json dependency
Area: Eval rig

Ticket 228 is ticket 1a of the specification of the eval and replay rig in its first form (#212), whose
decisions D1 and D2 this entry records for the repository.

**The home (D1).** The rig is one module directory of the simulation crate, `crates/tod-sim/src/eval/`, and
`crates/tod-sim/src/lib.rs` names it with the one line `pub mod eval;`. `eval/mod.rs` lays down the rig's whole
module list at once, seven `pub mod` lines: `case` and `recorder`, which ticket 1a fills; `version` and
`replay`, which ticket 1b fills; `interval`, which ticket 2 fills; and `report` and `render`, which ticket 3
fills. Each file that a later ticket fills holds its inner doc comment alone until then, so tickets 1b, 2 and 3
add no line to `eval/mod.rs`, and units that stand side by side edit no common source file.

The simulation crate is the home because it already holds what a byte-for-byte report needs: the benchmark
harnesses, the draw below a bound, and the source rules of the entry "The crate's rules"
(`docs/decisions/25-the-crate-s-rules.md`). Those rules bind every file of the directory, its test modules,
comments and string literals included: no `.lock()`, `impl Drop`, `HashMap`, `HashSet`, `thread_local`,
`static mut`, `Instant`, `SystemTime`, `std::thread` or `set_hook`. A crate of its own would duplicate those
rules, and the package `tod` as the home would put every rig file under the feeds of six measures. The crate is
of the `tool` layer, so no crate of the core, port, adapter or bin layer can name the rig; the package `tod`
reaches it through a dev dependency, which stands outside the layer check. A fenced block in the rig's
documentation that is no Rust example carries the word `text` or `json`, since the crate runs its doc tests.

No directory of a rig path holds one of the nineteen words that a measure's glob names (`core`, `intake`,
`inbox`, `store`, `queue`, `router`, `task`, `lease`, `ledger`, `record`, `blob`, `trace`, `search`,
`index`, `triage`, `runner`, `model`, `gateway`, `replay`), since those globs span directories; a file's name
may hold one, as `recorder.rs` and `replay.rs` do.

**The dependency (D2).** `serde_json` becomes a normal dependency of `tod-sim`. Its line moves from
`[dev-dependencies]` to `[dependencies]` with its declaration unchanged (default features off, feature
`alloc`), and the `[dev-dependencies]` header goes with it, since that line was the table's only entry.

- Reason: a case is read and written through `serde_json::Value` with no derive. A walk over the value
  requires an object at each level, where a derived reader takes an array in a struct's place, and a JSON
  reader written in the workspace would differ from the grader's library, which misleads every verdict.
- Count: the move adds four packages to the crate's normal tree, by `cargo tree -p tod-sim -e normal`:
  `serde_json`, `itoa`, `memchr` and `zmij`. `serde_core`, which `serde_json` also needs, stands there
  already through `tod-core`. The lock file keeps its bytes, since every package already stood in it.
- Check: `cargo deny check` with the campaign's configuration reads `advisories ok, bans ok, licenses ok,
  sources ok`, and `cargo deny check licenses advisories` reads `advisories ok, licenses ok`.
- The feature `std` stays off, so the reader takes text in memory through `serde_json::from_str`.
- The features `arbitrary_precision` and `raw_value` stay off as well: under `arbitrary_precision` an object of
  the one member `"$serde_json::private::Number"` with a string the feature parses becomes a number, and under
  `raw_value` an object of the one member `"$serde_json::private::RawValue"` becomes the value its string holds,
  which changes what the reader accepts. The reader parses both marker objects before each text and refuses the
  text as `Library` where either becomes another value than an object, so a build that turns either feature on
  for the `serde_json` the rig links reads no case, and the reader's unit tables turn red in it. A feature turned
  on for a build dependency or a host tool alone reaches another instance of the library, which the rig does not
  call.

**What this entry replaces, for the rig's case module.**

- In `docs/decisions/25-the-crate-s-rules.md`, the words "and on nothing else": `tod-sim` depends on
  `tod-core`, `tod-kernel` and `serde_json`.
- In `docs/decisions/64-limbo-runs-twelve-fault-modes-over-one-keyed-destination-dec.md`, the words "it stays
  test-only" of the sentence on `serde_json`, which is a normal dependency of `tod-sim` from this entry on, and
  the sentence "The library writes its JSON by hand": the rig's case module writes and reads its JSON through
  `serde_json::Value`. The LIMBO harness keeps its hand-written score line.
- In `docs/decisions/64-tod-sim-holds-the-rig-and-the-benchmark-harness-and-runs-the.md`, the sentence "The
  crate's dev-dependency `serde_json` stands outside that entry's rule on dependencies, as dev-dependencies
  stand outside the layer check: the rule names what the library depends on." `serde_json` is now a
  dependency of the library, and the rule on dependencies names it.

The rest of each of those entries stands.
