# The retrieval consumer is a writer of the task fact exposed for a served memory
Area: Kernel verbs

Ticket 405 makes `Retriever::gather` whole. The consumer stands inside the crate `tod-kernel`, behind its
feature `retrieval`, and it is a writer of the task fact `exposed` beside the writers that the decisions
`63-two-facts-on-a-task-record-what-it-took-in-and-read-and-read.md` and
`81-run-tool-is-a-third-writer-of-exposed.md` name. The two facts of a task row are written by the kernel's verbs
alone: a host outside the crate calls a verb and writes no task row by itself.

## The order of the fact commit

A Read whose content the consumer will hand on commits `exposed` before the content leaves the consumer, in this
order: the reply passes `accept`, its revision equals the expected one, its view is not behind, and then one
fenced put of the task row inside the attempt loop sets `exposed` where the row lacks it. Where the row already
holds `exposed`, the consumer puts no task row. The put sets `exposed` alone and lowers no fact; the consumer
never writes `read_private`, since a task outside its workspace's home compartment is offered no portable memory
(limit L7). A Read that gives no evidence commits nothing. A put that meets a conflict is planned again from a
fresh read of the task row, and the eighth conflict ends the call `Contended`. Where the put fails, the call
returns the kernel's error, no result and no content; behind a refused fence or the attempt bound the call reads
the task row once more and answers `TaskCancelled` where the task is cancelled, as `renew` does.

## What the gate's own reads write during a gather

Each claim of the candidate walk and of the reread is served by `Kernel::read` for the lease's task. That read
commits the gate's two facts for every claim it serves, kept or not: `exposed` for a claim of untrusted origin and
`read_private` for a claim of another compartment than the task's. Its commit carries no fence. In a call whose
query names a subject with a claim in another compartment, the gate's own commit puts `read_private` on the task
row whoever holds the lease, and `exposed` as well for a served claim of untrusted origin. A put of the consumer
that the fence refuses adds no fact, so behind `Err(LeaseLost)`, a cancel or a take of the lease the row holds
the facts that the gate's unfenced commits and the consumer's earlier fenced puts of the call gave it, and
nothing more. Facts only rise, and the gate's read is not changed.

## Two places where the specification leaves a reading

- A task whose identity derives but whose compartment is not its workspace's home compartment sends no Bind
  and no Find: every asked source and Tod's source hold `Denied`, and the fallback serves the kept claims
  through the gate. The binding would name an identity that the home-compartment rule refused, and limit L7
  offers such a task no portable memory.
- The candidates of a Find are the claims the walk kept. A claim revoked between the walk and the Find, for
  example while the Bind is out, still goes out as a candidate in that Find; the reread after the Find keeps it
  out of the result.

## What a Partial hands on behind a Read

Evidence that the call built stays in the result behind every answer of a Read but these:

- Behind `Denied` at a Read no item of that source is handed on: evidence of that source that the call built
  before that Read is dropped, no further request names the source, and the source holds the one gap `Denied`.
  A denial says that the principal lost the source.
- Where the host's switch is off at a judgement behind a Read or ahead of the next one, no memory item of the call
  is handed on, no further provider call is made, and each provider source that the Find asked holds
  `Unavailable`, switched off. The host turned retrieval off.
- Where a check ahead of a Read fails on the identity or on the home-compartment rule, no memory item of the call
  is handed on, no further Read is sent, and each provider source that the Find asked holds `Denied`.
- Where a Read of the call gave content, the consumer derives the identity and judges the home-compartment rule
  once more ahead of the result; where one fails, the result is as for a check that fails ahead of a Read. This
  costs one more read of the task row and its chain for a call that read content. A move behind that last check
  is not seen by this call.
- A reading of the clock that drops a Read's reply as late allows no further provider call, and each source that
  holds a selected key not read holds `Unavailable`, dropped.

Behind `Ended` at a Read no further request is sent, each provider source that the Find asked holds `Unavailable`,
ended, and the evidence built before that Read stays: an ended binding says that the binding's time ran out.

Tod's own records are handed on in each of these. Each Tod key of the result is served by `Kernel::read` again
after the last Read, so the gate judges it by the authority that stands at that moment: where a hook moved the
task row under a sibling scope, the sibling's chain decides whether the record is handed on, and a record it does
not read leaves Tod's source with `Denied`. The same holds for the items of the fallback.

`exposed` can stand committed for content that the result then drops: the fact records that the content reached
the host, and no commit lowers it.

## Tod's stored copy follows the task's compartment

The consumer stores no content. A turn that takes a memory as evidence passes its bytes to `Kernel::model_call`,
which puts the appended part as a blob of the task row's compartment. Tod's stored copy of a memory therefore
follows the task's compartment and not the provider's readers: a task whose chain reads that compartment can
reach the copy though the provider hides the entry from its principal (limit L13).
