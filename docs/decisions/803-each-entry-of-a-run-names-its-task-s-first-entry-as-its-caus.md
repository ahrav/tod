# Each entry of a run names its task's first entry as its cause
Area: Kernel verbs

Issue 803 carries out W2 of `190-what-the-level-2-fields-of-event-and-traceentry-mean.md` for the entries of a run.

- **The writer.** `entry_put` of the kernel's trace module writes every entry of a run but the one of the next item. It sets
  `cause` to the key of the first entry of the context's task. `first_key` derives that key from the task's id, so no verb
  gains a read, a put or a commit.
- **A call that nobody ended.** `settle_unended` copies the call's `request` entry. It sets `cause` from that entry's own task,
  since a request that an earlier build stored names no cause. `inputs` holds the request's key, as before.
- **What stands.** No stored entry is written again. An entry of an earlier build keeps `Cause::Unrecorded` or
  `Cause::Legacy`, which tells it from a new one.
- **The rule of the rig.** `run_paths` stands beside `fact_paths` and reads the same snapshot and the same map. It judges each
  entry of a run whose task the map holds: its cause is the task's first entry, and `causal_root` ends at the task's event. It
  fails as `I11.W2` at the entry. The engine reads the first entry's key from the store at the commit that makes the task, into
  the map's `firsts`, so a second `bind` entry of the same event is no first entry. An entry with an `outcome` under the label
  `bind`, `receipt` or `send` comes from a host's commit and stays with `fact_paths`, so the planted writer of issue 194 still
  fails by `I11.W7`. The edited-value case gains the edit that `I11.W2` rejects: it holds 18 edits, where file 271 says
  seventeen. The rule judges the checkpoints of the three worker cases. No run of the simulation makes an entry of a model call
  today: the kernel's cases and the rule's unit cases hold those.

These statements end as far as they give an entry of a run no cause; the rest of each stands. File 190: "The kernel's verbs
store each trace entry with its level 2 fields as `TraceEntry::new` sets them". File 205 on the verbs: "That sentence now holds
for the entries of a run". File 205 on the ids: "W2 and W3 bind the entries that verbs write", where the two host calls and the
model call path "are no verbs in that sense". File 404 on the gap: "Its cause is unrecorded". File 450 on the entry `reuse`:
"and the cause `Unrecorded`". File 665: "Its `cause` and `outcome` are those of that `request` entry", and in its table "each
other member", "as the `request` entry holds it": `cause` is the one of these that the fault does not take from the request.
File 194 on the rule `fact_paths`: the two values of the engine are three, with `firsts`, and the engine makes its key reads
also at a commit that makes a task. The edit of `run_paths` passes a `Paths` that maps one task.

Limits. A tool call, a question to a person, a read of a connector, a gathering that is whole, a request for an effect and its
send ahead of an outcome, and each decision of the host but the making of a task write no trace entry today. For them this does
not keep "each call, decision, effect, receipt and error has a trace entry"; further tickets hold them. A task that no verb
made, or that a build ahead of issue 205 made, has no first entry: a new entry of its run names a key that is not stored, and
the walk answers a dangling cause, as it does for a receipt. For such a task alone this does not keep the same words. The cause
is the task's first entry and not the call ahead; `run_entry_id` and its position give the order of a run's calls. That limit
touches no promise.
