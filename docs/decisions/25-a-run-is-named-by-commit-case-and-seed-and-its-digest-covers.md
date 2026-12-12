# A run is named by commit, case and seed, and its digest covers every decision
Area: Simulation rig

A case's name is its full libtest path. The trace holds one fixed-width record for each decision of a run: 16
bytes, four integer fields in little-endian order (`kind` as `u16`, `slot` as `u16`, `call` as `u32`, `value` as
`u64`), with no `usize`, so a debug and a release build and any host give one encoding. `slot` is the number of
the slot the decision belongs to, or `Decision::NO_SLOT` (`u16::MAX`) for a decision of the whole run; `call` is
the count of that slot's port calls that reached `before` ahead of the decision, 0 before its first, and for
`NO_SLOT` the count over every slot of the run. A nested slot's calls count on that slot. The digest is the
core's content hash of the records' bytes in order. Addresses, wall-clock time, minted ids and `Debug` text stay
out of the trace.

The units that push decisions stand side by side, so each keeps to a range of `kind` of its own and defines its
constants in the files it fills, whatever their module: U4, the seed expansion and the fault plan, `0x0100` to
`0x01ff`; U6, the world, the slots and the role core with the pump step, `0x0200` to `0x02ff`; U7, the engine,
its phases and liveness, `0x0300` to `0x03ff`; U8, the probe step and the `burst` scenario, `0x0400` to
`0x04ff`; U9, the host and run steps, the task plan and the `tasks` scenario, `0x0500` to `0x05ff`. A choice
among candidates records the number of candidates in the high 32 bits of `value` and the chosen candidate's plan
ordinal in the low 32 bits, so a run whose count of candidates or whose chosen ordinal changes gives another
digest. A change among the unchosen candidates that keeps their count leaves the record as it is; a unit that
needs the digest to see such a change records the candidates in a decision of its own. `run_case` and `sweep`
check that each report carries its case's name and seed, so the replay commands name the case and the seed that
ran, and both refuse a list that holds two cases of one name. `slot_ports` refuses `NO_SLOT` as a slot number,
so the mark of a decision of the whole run names no slot.

`run_case` and the binary print one report line for each run on a writer their caller passes in: the graded
tests pass standard error and print there any text that `run_case` returns, and the binary writes its report
lines to standard output. `sweep` prints nothing and returns its findings. The
line holds the case, the seed, the digest, the words
whose fault changed an event in the order `crash`, `duplicate`, `reorder`, `delay`, `skew`, the verdict with its
failure id, the counts of witnesses, premises and accepted states by name, and each phase's count of port
calls. The line holds no elapsed time. The failure ids form a closed list: a clause id, an end condition's name
with its clauses, `liveness-bound`, `dead-slot-bound`, `unclassified-error` and `panic`. A clause is text in the
rig, since the clause functions of the core arrive in a unit of their own.

The failure text of a failed run prints the case, the seed, the failure id with its detail, the words, the
digest, the last 16 decisions of the trace, oldest first, and two replay commands:
`TOD_SEED=<seed> cargo test -p tod-sim -- <case> --exact` and
`cargo run --release --locked --bin tod-sim -- --seed <seed> --case <case>`. Sixteen decisions cover the last
few port calls and the fault draws around them and keep the text short enough to read on a failing test's
output; the replay gives the rest.
