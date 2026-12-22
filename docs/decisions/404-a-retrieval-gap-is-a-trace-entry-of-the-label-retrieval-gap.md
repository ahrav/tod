# A retrieval gap is a trace entry of the label retrieval-gap
Area: Kernel verbs

Every lack of a result of `Retriever::gather` is a `Gap`: a source and a kind, and no key. The kinds are
`Part`, `Stale`, `Missing`, `Denied`, `Unavailable` with one of five reasons (absent, switched off, unavailable,
dropped, ended), `Rejected`, and `Withheld` with the class. The gaps of a result are a set, ordered by source name,
then by kind and then by reason or class, each in the order of the payload's words below.

## The entry

A `Partial` result writes one trace entry of the label `retrieval-gap` before the call returns it. The entry is an
entry of the call's run, written through the trace module's public host call `Kernel::record_trace`, with the
context of the lease's task: its id, the run, the task's scope and compartment and a cost of zero. Its cause is
unrecorded and its write carries no fence. No receipt's and no error's cause path passes through it: a caller
finds a gap entry by the run's trace, and `Partial` carries no id of it. A `Whole` result and an error write no
entry, but for an `OutcomeUnknown` from the entry's own commit, after which the entry may stand; a retried call
then writes a second one (L16). Where that write fails, the call returns the kernel's error and no result: a refused put of the payload
returns `KernelError::Trace`, and a worker clock past what an id holds returns
`KernelError::Trace(TraceError::IdUnavailable)` after the payload's blob was put. The same clock gives no request
id, so such a call sends no request and each source it reached holds `Rejected`.

## The payload

The payload is one blob in the task's compartment, UTF-8 text. Its first line is `retrieval-gap 1`. Where the call
sent a Bind, a line `bind <workspace> <principal>` follows, each id as the 32 lowercase hex digits of its scope's
16 bytes. A reader tells that line from the gap line of a source named `bind` by its two words of 32 lowercase
hex digits each, a form that no kind, reason or class word takes. Then one line
`<source name> <kind word>[ <reason or class word>]` stands for each gap, in the order of
the set. The kind words are `part`, `stale`, `missing`, `denied`, `unavailable`, `rejected` and `withheld`; the
reason words `absent`, `switched-off`, `unavailable`, `dropped` and `ended`; the class words `reference-only` and
`transient`. Each line ends with a line feed. The payload holds no key, query text, content, provenance or
revision, so its size is bounded by the asked sources times the kinds.

## The outcomes that give each kind

| Kind | The outcome that gives it, and the sources it names |
| --- | --- |
| `Part` | The Find's cover of the source is `Part`, current or unstated; the source's hits are used. |
| `Stale` | The cover is `Whole` or `Part` with a stated lag (`Behind`); no key of the source is used. |
| `Missing` | No outcome of this form of `gather`; the Reads of ticket 405 give it. |
| `Denied` | `Kernel::identity` denies the read or the home-compartment rule fails (each asked source); the Bind is refused for scope (each source of the Bind); the binding leaves a source of the Bind out; the binding grants no Find (each granted source); the cover is `Denied`. |
| `Unavailable(Absent)` | No provider is wired (each asked source). |
| `Unavailable(SwitchedOff)` | The switch is off at the first check (each asked source), at the check ahead of the Bind (each source left for the Bind), or behind a provider call (each source of that request). |
| `Unavailable(Unavailable)` | The Bind is refused for version or as unavailable; the Find answers unavailable; the cover is `Unavailable` or the reply names no cover of the source. |
| `Unavailable(Dropped)` | `accept` drops a reply; `BindRequest::take` refuses the offer; a Find reply passes its limit, holds a hit twice, names a source the Find did not ask, or holds a record hit. |
| `Unavailable(Ended)` | The Find answers that the binding ended. |
| `Rejected` | The host's list holds no such source; the Bind is refused for its session or as rejected; the Find answers rejected; the kernel mints no request id. |
| `Withheld(Transient)` | The host's list gives the source the class transient; no request names it. |
| `Withheld(ReferenceOnly)` | A usable hit of a reference-only source was selected; its key stays out of the result. |

Each row names the outcome at the step the source reached. A gap other than `Part` ends the source's way, so the
source takes no gap of a later step; a source whose cover is `Part` can also take `Withheld(ReferenceOnly)`.

## Why no fence

A fenced write through the trace module's crate-private guarded write was weighed. It needs no line of the trace
module and costs the guard transaction's lines in the consumer. It was left because a gap entry is an observation:
an entry written by a holder that lost its lease after the last lease check states a true lack of that call
(limit L16). A retried call writes another entry, so a gap entry is written at least once.

The consumer judges the lease one last time by one get of the task row ahead of the result. A lease lost or a task
cancelled behind that check and ahead of the return still leaves the call's result and its gap entry, which state
what that call lacked.
