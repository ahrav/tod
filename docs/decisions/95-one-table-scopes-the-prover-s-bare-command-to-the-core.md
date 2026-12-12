# One table scopes the prover's bare command to the core
Area: Formal evidence

The root manifest holds `[workspace.metadata.kani.flags]` with the one key `package = ["tod-core"]`. The pinned
Kani reads that table of the manifest where a run starts and turns it into its package flag, and cargo ignores
it, so each judge's command `cargo kani --harness <name>` at the workspace's root builds the core and its
dependencies alone under the prover's toolchain. Without the table each call would build every member, and a
member that fails there would fail all three harnesses. The text `kani` stands in the root manifest on that
header line alone, since a further key can turn a failing run green. The core's manifest holds it in one lint
entry alone, which the next entry states.

The compile probe decided the table over the fallback of no table. On the aarch64 worker, with Kani 0.68.0 and
CBMC 6.11.0, a probe harness of three lines that calls `FencingToken::new` and `successor` ran twice. With the
table, cargo's `Compiling` lines named the core and its dependencies alone (`serde`, `postcard`, `blake3` and
their build and macro crates), the run ended with `VERIFICATION:- SUCCESSFUL` and
`Complete - 1 successfully verified harnesses, 0 failures, 1 total.`, status 0, in 11.5 s of wall time. Without
the table, the run also built `tod`, `tod-kernel` and `tod-sim`, each compiled under the prover's toolchain, and
ended with the same two lines and status 0 in 4.3 s; that run reused the first run's build of the dependencies,
so the two times are not comparable. The core with `serde` and `postcard` compiles under the
prover's toolchain unchanged, so no line was reworded for the prover's build. The probe's harness was never
committed.
