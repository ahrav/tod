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

- A task whose identity derives but whose compartment is not its workspace's home compartment, or whose chain
  does not read that compartment, is offered no provider source: each asked provider source holds `Denied` and no
  request names it (the companion's step 4.4, limit L7). The rule covers provider sources alone, so Tod's
  candidates still go through the class check of step 4.5: under a `Durable` entry `tod` a Bind that names no
  source and the operation find, and a Find that carries the candidates, rank them. Where a Bind names no source,
  the judgement behind it and behind its Find compares the identity alone. Where a Bind names a source, that
  judgement compares the identity and judges the home-compartment rule; where either fails, each source the Bind
  or the Find reached holds `Denied`, Tod's source among them where it was left for the Bind, and no further
  request follows.
- The walk keeps a verified claim only if the version served by the gate still belongs to the requested subject.
  Before Find, the consumer checks the versions of the task, its scope chain and the kept claims. If they still
  match, the gate's decisions and the statements still apply. Otherwise the consumer rereads the kept claims
  through the gate. A revoked claim gives `Denied`; a changed version gives `Stale`. Neither goes to the provider.
  Where the second pass keeps no claim and the binding grants no source, the call sends no Find and goes on to the
  final reread with the gaps it holds. Where a Find is still to be sent, the call returns `Contended` if the
  authority changes after the judgement behind the Bind or a claim changes after the second pass kept it. These
  checks establish a snapshot before the send. The window that stays runs from that check to the provider's
  receipt of the Find: a claim revoked, rewritten or disputed inside it still goes out as a candidate in that
  Find, and the reread after the Find keeps it out of the result with `Denied` or `Stale`. The final
  reread still checks each selected key before use. The walk serves each key of the subject's index entry, denied and
  unverified keys included, until a sixty-fifth claim would be kept, and it runs before the call's deadline is
  read, so no count of keys and no deadline bounds it (limit L11). The deadline bounds the Bind: a Bind reply
  read past it is dropped and no Find follows.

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
  once more ahead of the result; where one fails, the result is as for a check that fails ahead of a Read. The
  check is `Kernel::identity` and the rule's own attempt, each of which reads the task row and each scope of its
  chain and then reads them again to compare versions: an uncontended check makes four gets of the task row and
  of each scope of the chain, and a row that moves adds a pass of the attempt loop. The same check runs ahead of
  every Read and every refresh. A move behind the last check is not seen by this call.

Behind `Ended` at a Read no further request is sent, each provider source that the Find asked holds `Unavailable`,
ended, and the evidence built before that Read stays: an ended binding says that the binding's time ran out.

A reading of the clock behind a Read that stands past the call's deadline allows no further provider call,
whatever `accept` answered: each source that holds a selected key not read holds `Unavailable`, dropped, a source
already denied at a Read keeps its one gap, and the evidence built before that Read stays in the result. Every
item of that result, Tod's reread records and the fallback's items among them, carries the call's one deadline,
which that reading has passed: a turn given one of them answers `Expired` where its own clock reading stands past
the deadline (limit L14).

A binding that grants Find and not Read serves no memory: each durable source with a usable hit holds `Denied`,
and no Read is sent. A reference-only source keeps its gap `Withheld` whatever the binding grants.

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

## What this file replaces

This file and `405-evidence-is-priced-inside-the-turn-s-quote-and-expires-at-it.md` replace six sentences of
ticket 404's decisions, since gather whole gives the query a subject, the result a fallback and the call its
Reads and rereads. The rest of those files stands.

- `404-the-retrieval-consumer-stands-beside-the-kernel-behind-the-f.md`, "at least one asked source": a query
  names at least one asked source or a subject, since the kept claims of a subject are candidates without a
  provider source.
- The same file, "`more` is false in a result that used no Find reply": `more` is the Find's own value, and it is
  also true where the fallback ran and more candidates were kept than the limit.
- The same file, "Loss of the grant or a different identity gives `Denied`": behind a Bind that names no source,
  and behind its Find, a different identity gives `Denied` and a loss of the home grant alone gives none, as the
  section above states; behind a Bind that names a source, both still give `Denied`.
- `404-a-retrieval-gap-is-a-trace-entry-of-the-label-retrieval-gap.md`, the cause "`Kernel::identity` denies the
  read or the home-compartment rule fails (each asked source)" of `Denied`: a denied identity, or one that the
  rule's own read of the task row and its chain does not give again, puts `Denied` on each asked source, Tod's
  included; a task whose identity derives and that fails the home-compartment rule puts `Denied` on each asked
  provider source, and Tod's source goes on to the class check.
- `404-a-retrieval-gap-is-a-trace-entry-of-the-label-retrieval-gap.md`, the cause "holds a record hit" of
  `Unavailable(Dropped)`: a record hit drops the reply where its key and version are no candidate of this Find
  or where it repeats one. A hit that matches is used only behind a usable cover of Tod's source and a gated
  reread.
- The same file, "A gap other than `Part` ends the source's way": a source holds a set of distinct gaps. Tod's
  source can hold the gap of its cover beside `Denied` or `Stale` from a reread, and a provider source the gap of
  its cover beside the gaps its Reads give until a Read answers `Denied`. That denial replaces the source's
  earlier gaps and ends further requests for it.

The 404 table has no row for a Read or a reread. A Read gives `Missing`, `Denied`, `Unavailable(Unavailable)` or
`Rejected` as its answer says, `Stale` for a view that is behind or a second `Changed`, `Unavailable(Dropped)` for
a dropped or late reply and `Unavailable(Ended)` for `Ended`. A reread of a Tod key gives `Denied` or `Stale`.
