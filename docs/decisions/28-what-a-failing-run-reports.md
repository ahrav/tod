# What a failing run reports
Area: Simulation rig

By the build plan's rule on review findings, a failing simulation run reports the invariant's clause, the seed
and the state at failure. The failure text of `report::Report` already holds the case, the seed, the words, the
failure id, the digest, the last 16 decisions and both replay commands. The evaluation entry adds the state:
the failure's detail opens with the count of violations, the snapshot's ordinal among the run's snapshots and the
snapshot's store time, and lists each violation with its function, its clause and what the snapshot holds at its
concern: the stored record with its store version for a record key (or that the key is absent), the source's log
of pushes and lengths for a source, the delivery id for a delivery, and the plan ordinal for a planned task. A
reader sees what was held without a replay. The case
`a_violation_through_the_evaluation_entry_names_its_clause_the_seed_and_the_state` breaks I1.b on purpose through
the entry and asserts the clause, the seed, the snapshot's ordinal and the held lengths in the text.
