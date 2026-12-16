# A derived limit stands beside each hardware measure; close is within 10 percent, and a term reads owed or infeasible
Area: Measures

This entry states the rule by which a reading of a measure is judged against what the hardware allows a correct
implementation. It writes the section "The rule for close" of the specification #213 in its own words. The entries
"The burst pair's derived limit is 18 synced commits"
(`224-the-burst-pair-s-derived-limit-is-18-synced-commits.md`), "Recovery's derived limit is 384 synced commits"
(`224-recovery-s-derived-limit-is-384-synced-commits.md`) and "The footprint pair's derived limit is what the mix
stores once" (`224-the-footprint-pair-s-derived-limit-is-what-the-mix-stores-on.md`) apply it to the three
subjects.

It replaces no line of "Bench targets print budgets, and a budget only tightens"
(`2-bench-targets-print-budgets-and-a-budget-only-tightens.md`) or of "No entry loosens a budget"
(`2-no-entry-loosens-a-budget.md`): every line of those two entries stands as the later entries of this area left
it. A budget still only tightens, and a derived limit is no budget.

## The words

- A *measure* is one of the six figures that a bench target of the package `tod` prints,
  `cargo bench -p tod --bench <measure>`: `burst_intake`, `oldest_pending_age`, `recovery_throughput`,
  `bytes_per_event`, `hot_bytes` and `cost_per_accepted_report`. A *hardware measure* is one of the first five. A
  *subject* is the burst pair (`burst_intake` and `oldest_pending_age`), recovery (`recovery_throughput`) or the
  footprint pair (`bytes_per_event` and `hot_bytes`).
- The *hardware class* is an aarch64 host with 64 processors and 123 GiB of memory and one general-purpose
  solid-state network block volume of 200 GiB with 3,000 provisioned operations a second and 125 MiB/s (131,072,000
  bytes a second), under XFS with 4,096-byte blocks. The derived limit of a time measure of this area, a rate or
  a time, is taken against that class. The derived limit of a byte measure rests on no hardware.
- A *reading* is a printed value of a bench target, or of the ladder's program for a rung or a measured form, with
  its commit, its count of runs and the hardware class. A *rung* is a row of the ladder table of the
  specification #213, and an entry cites it by its number; the table stands in that specification alone. A *term*
  of a subject is cited by the id the specification gives it: B1 to B8 for the burst pair, RT1 to RT6 for
  recovery, F1 to F8 for the footprint pair.
- The words *derived limit* name this rule's limit alone. The build plan's *measured limit*, in the entry condition
  of its sealed segments, is another figure, and no derived limit stands in for it.

## The rule

- **A count** is read from the code and confirmed by a trace of system calls, so it holds on every host. **The
  necessary count** is the least count that the build plan's correctness statements leave: the work that a correct
  implementation cannot avoid. **A stair** is the count under a lower set of statements, stated with what must
  change to step down to it.
- **Three bounds stand under three labels, and no text mixes them** (KTD1 of the specification). The *physical
  lower bound* of a time measure is the necessary count in device writes and bytes, and it takes a time only
  against a documented ceiling; that of a byte measure is the information the content holds. The *derived limit* is
  the necessary count against the volume's provisioned figures, and for a byte measure the necessary bytes; no
  reading enters it. The *best measured implementation* is a reading and never a limit.
- **The distance** is the derived limit over the reading for a rate, and the reading over the derived limit for a
  time or a size. A measure reads **close** within 10 percent: a rate at 90 percent of its derived limit or more, a
  time or a size at 1.1 times its derived limit or less. The ruling `ask:close-threshold` set the threshold.
- **A term** is one part of the distance, with the rung of the ladder that shows it. It reads `owed` where a change
  of the workspace's code, settings or adapter layout removes it and keeps the correctness statements, and also
  where that change waits for a ruling. It reads `infeasible` only where no rung of its layer does better and no
  such change removes it. Where a term could read either word, `owed` governs.
- **A measure takes one word:** close; `infeasible`, only where every remaining term reads `infeasible`, and never
  "at its limit"; or `owed`, with its remaining terms. The word is judged against the derived limit and never
  against a stair. A ticket takes named parts of terms and is accepted on their counts and readings, and the
  measure keeps its word (KTD3 of the specification).
- **A refutation.** A byte reading under its derived limit refutes the derivation. A time limit is a count at
  provisioned rates, and the volume passes those rates for spans under a second, so a reading of a time or a rate
  that does better than its derived limit refutes the derivation only where the traced count of device writes or
  bytes stands under the necessary count.
- **What the rule leaves as it stands.** The measure gate still compares a head with its base and holds no fixed
  figure. A derived limit is no entry condition of later work.

## The cost measure

`cost_per_accepted_report` takes no derived limit and no threshold, and reads `owed`. No hardware bounds it and
nothing of it is measured: its bench target prints a budget, no code path spends on a model, and the replay set
holds no case. The inputs of its floor are not counted yet, so this entry states no figure and no distance for it.
