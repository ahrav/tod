# The commit that stores an intent puts a trace entry that names it
Area: Kernel verbs

Issue 811 gives each new intent of an effect an entry, so an operation is found from its event ahead of any outcome. The limits
below name the operations and the tasks for which that does not hold.

- **The writer.** Two commits put operations as `Intended`: that of `request_effect` and that of a continuing or parking step.
  Where such a commit puts at least one, `put_effect` of the module `entries` adds one entry of the kind `effect`. Its `inputs`
  are the keys of the operations that this commit puts, each once and in ascending order. Its `cause` is the first entry of the
  task that asks, and it holds that task's host run, scope and compartment, the blob of no bytes and no `outcome`. So a new
  intent, one with other words and one that a task takes over each stand in an entry of the task that asked.
- **Its id.** The framing of file 205 with the role text `effect`, the task's id, and the version of the task's row that the
  commit replaces, as 8 little-endian bytes. Both commits put that row under this version, so two applied commits of one task
  propose two ids. `effect` is the sixth role of a verb's entry. No `TraceLabel` is `effect`, so no derived id of a run's entry
  hashes the same bytes. `record_trace` stores the label `effect` where the host gives it, under a minted id and with no input.
  The known answer for the task of file 205 at version 258 is `01a3185c5000e8be8c4afed24ac50e31`.
- **Its time.** `created_at` is the latest `created_at` of the operations that the entry names. Where one of them is new, that is
  the clock reading that the plan made for it. Where each replaces a stored row, it is the time at which the youngest was first
  stored, ahead of this commit, and the order of such entries follows from no field, which touches no promise. The entry costs no
  port call in a commit that fits, so no failed reading of the clock refuses a replacement.
- **The bound.** The step counts the entry against the 64 places ahead of its first payload. The check of an oversized plan
  reads the entry's absent key behind the operations and ahead of the events. So the greatest step holds 61 new effects, and 60
  beside one event.
- **The mark of a send** keeps its commit and the depth of a scope chain that it bears.
- **The rule of the rig.** `effect_entries` stands beside `run_paths`, over the same snapshot and the same map. Each stored
  operation of a task that the map holds, in every state, is named by an `effect` entry of the same task. It fails as `I11.W8` at
  the operation, and an operation of a task outside the map counts nothing. This clause is the rig's own and no form of the
  convention W8 of file 205. `I11.W2` judges the path of the entry. In a pass with no verb mark the engine maps a task only from
  the commit that creates its row.
- **The two controls.** A writer that records no cause stops at its first intent by `I11.W2`. A second one leaves the cause out of
  the entries of receipts and errors alone and stops by `I11.W7`. The edited-value case holds 19 edits.

These statements end; the rest of each file stands. File 82 on the order of a step: "one put for each intent, one for each
handled event and the task's put" with its legs of 62 and 63 new effects, now 61 and 62. File 82 on the size rule: the list of
the puts that follow, which gains the entry's key. File 172 loses no sentence: its rule holds for this key as for each row that
the commit would put. File 190: that the verbs store an entry with its level 2 fields "as `TraceEntry::new` sets them", for
this kind. File 194 on the planted writer: "a run that failed with `I11.W7` passes", and the switch `no_cause`, now of three
values. File 205 on the verbs: "No other verb writes an entry of the causal path", for a step and `request_effect`, and
"Every entry of this increment holds `Completed` or `Failed` in `outcome`". File 205 on the ids: "The roles are a closed set of
five", now six, and the third field "here holds 32 bytes or none". File 467: `destinations.len() + 2 > TRANSACTION_BOUND` and
"from 63 intents on", now 3 and 62, with each "step of 63 intents or more"; its `BULK` of 63 stays and passes the bound by two
places. File 725: the 2 of `over_bound`, now 3 for a step that goes on or parks and 2 for a finish, and the steps of 63 and 62
effects of its read credit, now 62 and 61. File 803: that "a request for an effect" writes no trace entry, for its intent; that
the planted writer "still fails by `I11.W7`"; and "it holds 18 edits".

Limits.

- **An entry of an attempt is not promised here.** Where the destination answers that it is unavailable, no outcome is stored,
  and the operation can stay `Dispatched` with the entry of its intent alone, however often it is sent. For that error this does
  not keep "each call, decision, effect, receipt and error has a trace entry".
- **An operation of an earlier build** that no later commit puts as `Intended` again has no entry of its intent. For such a row
  this does not keep "each effect has a trace entry".
- **A task with no first entry,** which no verb made or which a build ahead of issue 205 made, still gets the entry of its
  intent. Its cause is a key that is not stored, and the walk answers a dangling cause, as file 803 says of a run's entry. For
  such a task this does not keep "a trace entry with a complete path".
- **The host's decisions** have no entry of their own yet. For them this does not keep the same words.
- A step holds one new effect less. It touches no promise.
