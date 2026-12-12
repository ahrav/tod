# The model is checked by TLC on one finite instance
Area: Formal evidence

`quint verify quint/tod_kernel.qnt --main main --backend tlc --apalache-version 0.63.0 --invariants i2 i3 i6`
runs the TLC of the pinned Apalache distribution on the model's translation (decision 7). Each `quint` command runs
from a new scratch directory outside the checkout, with `TMPDIR` inside it and the model named by its path in the
checkout, since `verify` writes `_apalache-out/` in its working directory. The check assumes that no other
Apalache server answers at Quint's default endpoint, so the translation comes from the 0.63.0 server that the same
invocation starts; one `quint verify` runs at a time on a host, and isolating the endpoint for each run is the
work of the model's lane in the records ticket. That server listens on every interface at port 8822 while it
translates, so from the strength step's last model commit on each `quint verify` of this ticket runs inside a
network namespace that holds the loopback interface alone (`unshare -r -n`, then `ip link set lo up`), by the
lead's ruling; the runs before it went out on the worker's own network. The instance: two
workers, one task, one wait, one logical action, fencing tokens up to 3 (grants and cancels together), one kill,
one send in flight and one pending read a worker, and a worker starts a verb only with no send of its own in
flight and no read of its own pending (`oneVerb(w)` at `claimRead`, `settleRead`, `staleCommit`, `renew`,
`registerWait`, `park`, `finish`, `requestEffect` and `mark`). That start bound is a limit of the instance: it
leaves out every verb a worker starts while its own send is in flight or its own read is pending, a renewal
that overlaps the same worker's call among them, and it bars neither the other worker's steps nor the commit,
the send or the outcome of a verb already started. Deadlock checking is off, as the bounds of `model-i2` fix:
some states have no successor, such as a `Done` task whose operation has settled with both workers idle, and at
the token's cap no claim read or cancel is enabled. The check claims no deadlock freedom and no progress.

The check ran on the checking host under Quint 0.35.0, Apalache 0.63.0 and Java 21 (`openjdk version "21.0.13.1"
2026-11-17 LTS`), with TLC's 32 search threads (`32 workers` in its own line) on 32 cores and an 8192 MB heap.
On the model of commit `6593a980bc2f` it exited with status 0 and found `<d>` = 5690695 distinct states. Its four
result lines, as the host printed them, all on standard output:

```text
Model checking completed. No error has been found.
28670429 states generated, 5690695 distinct states found, 0 states left on queue.
The depth of the complete state graph search is 34.
[ok] No violation found (17025ms).
```

The checks at commits `aff99a990834` and `307015c35d9f` printed the same first three lines: between `aff99a990834`
and `6593a980bc2f` only the directed runs in `module main` changed, leaving the checked instance unchanged. Earlier
completed checks of the model's previous revisions found the same 5690695 distinct states at printed depths of 34
and 35, and a search of the same translation with TLC's coverage on printed 36: TLC's breadth-first search with
several threads can print another depth in another run, so the distinct-state count is the figure to pin. The
states generated fell from 28811631 to 28670429 when `mark`'s guard changed from a disjunction to a choice by the
row's state: TLC enumerates each disjunct of an action as its own branch, so the old guard generated a successor
twice where both disjuncts held, and the distinct states are the same. The checker's estimates of a missed state
from a fingerprint collision at `6593a980bc2f`: `calculated (optimistic):  val = 7.1E-6` and `based on the actual
fingerprints:  val = 1.0E-6`; the second figure differs between runs of one model.

The result is `exhaustive-within-bounds` on this instance, under decision 8's assumption: a commit tests its
guards and applies its puts as one step, and outside `claim` and `settle` a verb's read and its commit are one
step too, so a fenced verb, the cancel and the outcome commit against a write between their read and their
commit stay outside the model and rest on the store's version test and the port's suite; the sealed cases run the
kernel's verbs one after another and reach no commit inside another running verb. The
three sheets' limits, stated with the result:

- `model-i2`: model only. One task and one action exclude cross-task identity; payload and wording, scopes,
  authority, events, a second kill, real time and a destination that loses its records are outside the model.
  Neither the real destination's behavior nor the kernel's code was checked. The per-worker start restriction is
  a limit of the exhaustive instance, not a guarantee about all kernel callers.
  The set of held writes stands for the destination's contract that it keeps one write per operation id, also
  when deliveries overlap: `oneWrite` checks that the workers derive one key, not that a destination deduplicates,
  and the record store's fence guards the mark, not the delivery. No conjunct observes `mark`'s empty-lookup guard
  on a send again from `Dispatched`; the directed runs `lostKeepsWriteTest` and `droppedAdmitsRetryTest` observe
  it on one schedule.
- `model-i3`: the limits of `model-i2`. Early registration chooses a Boolean; it does not model a pending event.
  `expire` admits every clock; checking a real deadline is outside the instance. Only commits are atomic; the
  interval between a read and its commit is explored.
  Each read step takes its inputs as one snapshot, so the interval explored starts at that snapshot.
- `model-i6`: the limits of `model-i2` and `model-i3`. Ordinary puts can replace a token in the store; only
  modeled kernel actions constrain writes here. No proof of store clock accuracy, completion after a kill or
  actual adapter atomicity. A wrong fence can admit a stale put in the model. An actual kernel transaction also
  guards the task version; dropping only its fence did not suffice to apply such a write in the store checks.

The model-to-code link is no part of this increment (the decision panel's ruling `ask:c9-link-later`), so no
check here shows that the core's functions agree with the model's edge definitions, and no check calls a
kernel verb or a store. The records ticket of the first formal enrollment pins the distinct-state count in the
model's lane and adds the model's digest entries.
