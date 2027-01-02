# Evidence is priced inside the turn's quote and expires at its call's deadline
Area: Kernel verbs

Ticket 405 gives `Retriever::gather` its items as evidence and adds one model turn that takes them. Both stand
behind the kernel's feature `retrieval`.

## Evidence

An `Item` is a Tod record (its key, its row version and the claim's statement) or a portable memory of a durable
provider source (its source, key, revision, provenance and content). Each carries the deadline of the call that
gathered it. Its `Debug` text names a record by its key and version and a memory by its source, key and
revision; `Item::bytes` gives the statement or the content.

A caller that needs Tod's records names a subject in its query. `Whole` is whole over what the query asked: the
sources it named and, where it names a subject, Tod's source.

Where the provider's part leaves Tod's source without an accepted cover that is whole or a part and not behind,
the kept claims are served by the fallback: after the ranked items, in key order, up to the limit. Tod's source
then holds the gap that names the cause, and each such item is a kept claim of the subject that no Find matched
to the query's text. A gap `Unavailable`, `Rejected` or `Withheld` on Tod's source tells a caller that the
records of the result came from the fallback. `Denied` and `Stale` on Tod's source stand both behind a cause of
the fallback (a denied identity, an identity that changed at the judgement behind the Bind or the Find, the
home-compartment rule failing there behind a Bind that names a source, a Bind refused for scope, a binding
without Find, a cover denied or behind) and
beside ranked items where the reread drops a ranked key, so these two kinds alone do not tell an item's origin,
and the result carries no other mark of it. A Tod cover in a Find that carried no candidate is no cover of Tod's
source. Ranked items stand first, up to the limit, and the fallback's follow, up to the limit, so a caller that
sets a limit of n is ready for up to 2n items; `more` is true where the Find said so or more candidates were kept
than the limit. A gap `Part` on Tod's source stands beside ranked items that a Find matched: it names a
sixty-fifth kept claim or a partial cover.

The reread hands a Tod record on where the gate serves it and its row version equals the version the walk kept.
It reads no state: under the record store's rule that each put raises a row's version, an equal version names the
`Verified` row that the walk kept, so a claim disputed or rewritten after the walk gives `Stale` by its version.

A memory whose Read answered `Changed` is read once more under the revision that now stands. The text that such
a refresh hands on was ranked by no Find.

## One turn with evidence

`evidence_turn(kernel, lease, run, policy, own, evidence, limit)` reads the store's clock once. Where the reading
has passed the deadline of one item, it answers `EvidenceTurn::Expired` and calls nothing, writes nothing and
sends nothing. Otherwise it joins `own` and then each item's bytes, in the order given, with nothing between
them, and passes the joined bytes as the appended part of one `Kernel::model_call` with the caller's limit. The
retrieved bytes share the data role with the caller's bytes, and no marker stands between them: the
specification's plain join (TN-1) sets aside for retrieval evidence the label and the escape that
`158-a-job-s-output-reaches-a-run-as-a-tool-result.md` gives a job's output, and that decision's own words hold
here too: a label and an escape are no boundary. The bounds on evidence are the task's fact `exposed` and the
host's admission of each effect. The turn returns the answer of `Kernel::model_call` as `EvidenceTurn::Model`, or
that call's error as it is. The consumer has no other route to the model port and makes no reservation of its
own.

Inside `model_call` the quote covers the instruction, the run's stored history and the appended part, and it
stands before the reservation, so evidence is priced before any spend is held. A quote above the limit answers
`ModelOutcome::OverLimit` with nothing written and nothing sent. That answer comes after the Reads and after the
`exposed` commit, and the turn trims nothing: content has no bound in contract version 1, and the turn's limit
is the one bound on it. Evidence that entered a run's history is quoted again by each later turn of that run.

## The window between gather and the turn

The deadline of a call is at most a third of the lease term, 10,000 ms, after one reading of the store's clock.
The turn judges that deadline and, as every turn does, the chain's read of the task's own compartment. It does
not judge again the gate's read of a Tod record of another compartment or of a flagged claim, the host's
retention class, the provider's own access rule or the switch: a change of one of those inside the window still
reaches the prompt, the stored input and the run's history (limit L8). The deadline bounds the age of the gate's
reread at the use; it does not close the window. An evidence value names no task, so the turn trusts its host
caller that the items were gathered under the lease it passes (limit L21). An item's fields, its deadline and its
bytes among them, are public, and the turn judges the values it is handed.

## Replay

A replay is `Kernel::rebuild_prompt` over the run's request entry. It reads the record store and the blob store
and asks no provider, so a prompt rebuilt with the provider unavailable or the host's switch off equals the prompt
that was sent. A stored turn names no source, key or revision for its evidence, and nothing records where the
caller's bytes end (limit L20).
