# tod-sim takes the package tod as a dev-dependency
Area: Eval rig

Ticket 695, the second of the paired comparison of four triage arms (#684). The cases of the arms give each event of the
frozen set to the landed door, play the landed triage course, and open a copy of a stopped root. All three stand in the
package `tod`.

**The rule.** `crates/tod-sim/Cargo.toml` holds `tod = { path = "../tod" }` under `[dev-dependencies]` and names no
feature. Its first user is the test target `comparison_arms`, which calls `tod::triage::route::route`,
`tod::stores::create` and `tod::stores::open_as_found`, and mounts four support files of `crates/tod/tests/p7/` by path.
Through `world.rs`, one of the four, it also takes `crates/tod-kernel/tests/support/script.rs`, and through `peer.rs` the
bytes of `crates/tod/goal/triage.md`, which that file compares with the prompt that a session is handed. The four files
themselves call `tod::link`, `tod::peer`, `tod::session`, `tod::serve::run` and `tod::triage`. No file under
`crates/tod-sim/src/` names the package `tod`: the reads of a root take a `&dyn RecordStore` of the core.

**The landed sentence on the crate's dependencies.** `694-the-frozen-set-of-the-triage-comparison-is-read-whole-or-ref.md`
says: "From this entry on `tod-sim` depends on `tod-core`, `tod-kernel`, `serde_json` and `serde`, and on nothing else." It
widened the sentence of `228-the-eval-rig-s-home-and-its-serde-json-dependency.md`: "In
`docs/decisions/25-the-crate-s-rules.md`, the words "and on nothing else": `tod-sim` depends on `tod-core`, `tod-kernel`
and `serde_json`." Both speak of normal dependencies, and those four stay the whole list. This entry adds the one
dev-dependency beside them.

**The two packages name each other.** The package `tod` holds `tod-sim` as a dev-dependency since ticket 229, and now
`tod-sim` holds `tod` as one. Cargo admits a cycle that passes through dev-dependencies: each library is built from its
normal dependencies alone.

**The cost.** A test build of `tod-sim` also compiles `tod` with its default features, the bundled SQLite source among it. By
`cargo tree -p tod-sim -e normal,dev`, on Linux on aarch64 and with build dependencies left out, it reads 52 packages where it
read 22, and by `-e normal` it reads 22 before and behind the change. A test build of `tod` compiled `tod-sim` already, and
every other build compiles what it did. No package enters the workspace, and the lock file gains one line.

**The gate's reading.** With the edge and its first user in place, the layer check reads 16 crates with 0 faults, since it
passes over dev-dependencies. `cargo deny check` with the campaign's configuration reads
`advisories ok, bans ok, licenses ok, sources ok`. `cargo machete` finds no unused dependency. So the cases stand in a target of
`tod-sim`, as the ticket asks where the three checks pass.
