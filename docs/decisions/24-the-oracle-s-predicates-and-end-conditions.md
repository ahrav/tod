# The oracle's predicates and end conditions
Area: Invariant tests

Decision numbers in this entry and the three after it are those of the simulation rig's specification (#17).

The simulation rig judges its runs with pure functions of `tod-core`, in the module `predicates`
(`crates/tod-core/src/predicates`). They read values alone and call no port, no kernel transition and no
operation id derivation, so they stand independent of the kernel they judge. Every function returns a `Tally`:
its violations, each with the function's name, exactly one clause id as text and the key, source, delivery or
planned task it concerns, and a count, by the function's name, of the instances whose premise held. An end
condition also counts, by name, each accepted state below. `check_state` runs `i1_a`, `i1_b` and `i3_a`;
`check_step` runs `i3_c`, `i3_d`, `i6_h` and `i2_a`; `check_end` runs `end_intake`, `end_operations`,
`end_waits` and `end_work`; each joins the results in that order. `i5_e` and `i6_c` take further values and the
caller runs them beside those entries. `Tally` carries `#[must_use]`, so every function that returns one warns
when its result is dropped.

A `Snapshot` holds the store's time, every record with its store version in key order, each source's pushed
delivery keys in push order with the push ordinals of the stored and the acknowledged position (0 for the start,
`n` for a position at the `n`th push, and a position past the last push keeps its own ordinal, so an
acknowledgement ahead of the stored position fails I1.b also where no push lies between them), and each
destination's held writes and `sends`. `Snapshot::new` keeps the last input under a repeated key or name. `stamped` copies it with another time, since the caller of `i5_e`
stamps the store's time at the probe. A `RecordDiff` holds the keys whose store version differs between two
snapshots, in key order: a new key, a key one snapshot lacks, and an equal record put again under a higher
version all count. State functions read one snapshot; step functions read two consecutive snapshots and the
later one's time, since a clock move takes no snapshot of its own.

| Function | Kind | Clause and condition | Premise counted |
|---|---|---|---|
| `i1_a` | state | I1.a: each push at or before the stored position has a stored event with its delivery id, and the stored position lies at or before the last push | each push at or before the stored position |
| `i1_b` | state | I1.b: the acknowledged position never passes the stored one, both read as push ordinals | each source acknowledged past 0 |
| `i3_a` | state | I3.a: a `Handled` event with a correlation id has its wait stored and not `Open` | each such event |
| `i5_e` | state, with a source and the probe's answer | I5.e with I5.f: the answer's state is one the snapshot allows (below) | each call |
| `i3_c` | step | I3.c: a wait that is not `Open` before the step is equal after it, store version included | each such wait |
| `i3_d` | step | I3.d: a wait enters `TimedOut` only where the later time is at or past its deadline: the deadline the earlier snapshot stores for the `Open` wait, or the wait's own stored deadline where it is first stored as `TimedOut` | each wait `TimedOut` after and `Open` or absent before |
| `i6_h` | step | I6.h: a task that enters `Cancelled` stores a higher fencing token than the earlier snapshot stores for it; a task first stored as `Cancelled` fails, since only a cancel of a stored task stores `Cancelled` | each such task |
| `i6_c` | step, with the task and the token of the lease of the verb in flight | I6.c and I6.d as one id, `I6.c, I6.d`: the snapshot before the difference stores the lease's token for the lease's task; I6.h: that task is not `Cancelled`. A token mismatch reports `I6.c, I6.d` alone, and I6.h stands where the token matches | each difference that is not empty and not exempt |
| `i2_a` | step | I2.a: an operation stored before the step stands after it under the same id with the same task, destination and compartment, its task's `serves` and compartment unchanged where both store the task; an operation `Intended` in both snapshots may pass to another task that serves the same finding, both tasks in the operation's compartment in the earlier snapshot and the receiving one also in the later; a return to `Intended` fails | each operation stored before |

`i6_c` reads no expiry and no time. The caller decides which differences belong to a fenced verb; the function
judges the one it is given.
